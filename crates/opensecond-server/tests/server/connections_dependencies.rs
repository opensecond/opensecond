//! What waits on which connection (ADR 0046, PR 3): the links the gate observes and the
//! morning brief declares, the steps blocked while a connection is out and resumed exactly
//! when it is back (never one the owner changed meanwhile), an expired sign-in's one Needs-you
//! item with its snooze, the live `connection.auth_expired` and `connection.recovered`
//! events, what the morning brief says it skipped, and the `dependents` and `impact` every
//! view shows.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests and their helpers: a failure fails the test"
)]

use std::time::Duration;

use http_body_util::BodyExt as _;
use opensecond_api::connections::{ConnectionDependenciesPage, ConnectionView, ConnectionsPage};
use opensecond_api::paths;
use opensecond_core::task::plan::{Edit, NewStep, StepRef, StepState};
use opensecond_core::task::{Owner, Status, TaskId, Who};
use opensecond_db::{Database, NewTask, StoredConnectionState, StoredConnector};
use opensecond_server::services::connections::lifecycle::LifecycleEvent;
use serde_json::json;

use crate::common::{Call, TestApp};

/// The next SSE frame of `events`, as text.
async fn next_frame(events: &mut axum::response::Response) -> String {
    loop {
        let frame = tokio::time::timeout(Duration::from_secs(5), events.body_mut().frame())
            .await
            .expect("an event")
            .unwrap()
            .unwrap();
        let chunk = String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap();
        if chunk.contains("event: ") {
            return chunk;
        }
    }
}

/// Frames until one names `event`.
async fn frame_named(events: &mut axum::response::Response, event: &str) -> String {
    for _ in 0..12 {
        let chunk = next_frame(events).await;
        if chunk.contains(&format!("event: {event}")) {
            return chunk;
        }
    }
    panic!("no {event} event");
}

async fn task_with_plan(
    app: &TestApp,
    db: &Database,
    title: &str,
    steps: &[(&str, StepState)],
) -> TaskId {
    let task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: title.to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
        )
        .await
        .unwrap()
        .id;
    let steps: Vec<NewStep> = steps
        .iter()
        .map(|(title, state)| NewStep {
            title: (*title).to_owned(),
            state: Some(*state),
            ..NewStep::default()
        })
        .collect();
    db.tasks()
        .set_plan(task, &steps, None, Who::Assistant, app.clock_now())
        .await
        .unwrap();
    task
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one outage's whole way: links, the block, the owner's change, the resume"
)]
pub(crate) async fn a_paused_connection_blocks_the_steps_waiting_on_it_and_resumes_only_untouched_ones()
 {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    app.mac
        .hands_answer("/apps", json!({ "text": "Notes: 1 window" }));

    // Task A is on its first step when it uses the Mac; task B uses it before it starts any.
    let a = task_with_plan(
        &app,
        &db,
        "Tidy the notes",
        &[
            ("Open Notes", StepState::Doing),
            ("Write the list", StepState::Todo),
        ],
    )
    .await;
    let b = task_with_plan(
        &app,
        &db,
        "Count the windows",
        &[
            ("Look at the apps", StepState::Todo),
            ("Report", StepState::Todo),
        ],
    )
    .await;
    for task in [a, b] {
        let result = app
            .call_tool("mac_apps", json!({ "task_id": task.get() }))
            .await;
        assert_ne!(result.is_error, Some(true), "{result:?}");
    }

    // Observed: each task, and the step A was on.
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
    let a_step = format!("{}:1", a.get());
    assert_eq!(subjects, {
        let mut want = vec![
            ("plan_step", a_step.as_str(), "read"),
            ("task", a_id.as_str(), "read"),
            ("task", b_id.as_str(), "read"),
        ];
        want.sort_unstable();
        want
    });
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

    let mut events = app
        .send(
            Call::get(paths::CONNECTION_EVENTS)
                .token(&session)
                .request(),
        )
        .await;

    // Paused where nothing told the lifecycle: the gate's refusal does. A's step and B's next
    // one are blocked, with the reason and a note.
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
    assert_eq!(paused.dependents.steps, 1);
    assert_eq!(
        paused.dependents.routines, 1,
        "the morning brief reads its calendar"
    );
    assert_eq!(paused.alert, None, "a pause asks nothing of the owner");
    let plan = db.tasks().plan(a).await.unwrap().unwrap();
    assert_eq!(plan.steps[0].state, StepState::Blocked);
    assert_eq!(
        plan.steps[0].blocked_reason.as_deref(),
        Some("connection:hands")
    );
    assert_eq!(
        plan.steps[0].note.as_deref(),
        Some("Waiting on Your Mac: it is paused in Connections")
    );
    assert_eq!(
        plan.steps[1].state,
        StepState::Todo,
        "not linked, not started"
    );
    let plan = db.tasks().plan(b).await.unwrap().unwrap();
    assert_eq!(plan.steps[0].state, StepState::Blocked);
    assert_eq!(plan.steps[1].state, StepState::Todo);

    // The detail shows the impact; the morning brief says what it skips.
    let detail: ConnectionView = app
        .call(Call::get(&paths::connection("hands")).token(&session))
        .await
        .read_as();
    let impact = detail.impact.expect("the detail has its impact");
    assert_eq!(
        impact.tasks.iter().map(|t| t.id).collect::<Vec<_>>(),
        [a.get(), b.get()]
    );
    assert_eq!(impact.steps.len(), 2);
    assert!(impact.steps.iter().all(|s| s.blocked));
    assert_eq!(impact.routines.len(), 1);
    assert_eq!(impact.routines[0].id, "morning_brief");
    assert_eq!(
        impact.routines[0].line,
        "Morning brief skips its calendar check while Your Mac is paused."
    );
    let list: ConnectionsPage = app
        .call(Call::get(paths::CONNECTIONS).token(&session))
        .await
        .read_as();
    let hands = list.connections.iter().find(|c| c.id == "hands").unwrap();
    assert_eq!(hands.impact, None, "the list carries counts only");
    assert_eq!(hands.dependents.tasks, 2);
    assert_eq!(
        app.state
            .connections()
            .unwrap()
            .brief_skips("morning_brief")
            .await
            .unwrap(),
        ["Skipped calendar check because Your Mac is paused"]
    );

    // The owner takes B's step on by hand while it is blocked: it is theirs now.
    db.tasks()
        .edit_plan(
            b,
            &Edit {
                step: Some(StepRef::Id(1)),
                note: Some("I'll count them myself".to_owned()),
                ..Edit::default()
            },
            None,
            Who::Person,
            app.clock_now(),
        )
        .await
        .unwrap();

    // Resumed: only A's step goes back to where it was, with its note then.
    let resumed: ConnectionView = app
        .call(
            Call::patch(&paths::connection("hands"))
                .token(&session)
                .json(&json!({ "paused": false })),
        )
        .await
        .read_as();
    assert_ne!(resumed.state.as_str(), "paused");
    let plan = db.tasks().plan(a).await.unwrap().unwrap();
    assert_eq!(plan.steps[0].state, StepState::Doing);
    assert_eq!(plan.steps[0].note, None);
    assert_eq!(plan.steps[0].blocked_reason, None);
    let plan = db.tasks().plan(b).await.unwrap().unwrap();
    assert_eq!(
        plan.steps[0].state,
        StepState::Blocked,
        "the owner's, left alone"
    );
    assert_eq!(
        plan.steps[0].note.as_deref(),
        Some("I'll count them myself")
    );
    let recovered = frame_named(&mut events, "connection.recovered").await;
    assert!(recovered.contains("\"resumedSteps\":1"), "{recovered}");
    assert!(recovered.contains("\"reason\":\"paused\""), "{recovered}");
    assert_eq!(
        app.state
            .connections()
            .unwrap()
            .brief_skips("morning_brief")
            .await
            .unwrap()
            .len(),
        0
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one expired sign-in's whole way: the item, the gate, the snooze, the recovery"
)]
pub(crate) async fn an_expired_sign_in_raises_one_needs_you_item_that_snoozes_and_is_withdrawn() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let id = "google-calendar:work";
    let mut stored = StoredConnector {
        id: id.to_owned(),
        connector: "google-calendar".to_owned(),
        account: Some("jordan@northwind.example.com".to_owned()),
        label: Some("Work Calendar".to_owned()),
        config: "{}".to_owned(),
        auth: "expired".to_owned(),
        tools_hash: None,
        tool_groups: None,
        last_ok_at: None,
        failures: 1,
        last_error: Some("invalid_grant".to_owned()),
        created_at: None,
    };
    db.connectors().put(&stored, app.clock_now()).await.unwrap();
    let mut events = app
        .send(
            Call::get(paths::CONNECTION_EVENTS)
                .token(&session)
                .request(),
        )
        .await;
    let connections = app.state.connections().unwrap();

    // Out: one item, however often it is looked at.
    assert_eq!(
        connections.reconcile().await.unwrap(),
        [LifecycleEvent::AuthExpired(id.to_owned())]
    );
    assert_eq!(connections.reconcile().await.unwrap().len(), 0);
    let expired = frame_named(&mut events, "connection.auth_expired").await;
    assert!(
        expired.contains("\"kind\":\"connection_auth\""),
        "{expired}"
    );
    let view: ConnectionView = app
        .call(Call::get(&paths::connection(id)).token(&session))
        .await
        .read_as();
    let alert = view.alert.expect("its Needs-you item");
    assert_eq!(alert.kind, "connection_auth");
    assert_eq!(alert.title, "Sign in to Work Calendar again");
    assert_eq!(alert.action, "reauth");
    assert_eq!(alert.reauth, paths::connection_reauth(id));
    assert!(!alert.snoozed);
    let task = TaskId::new(alert.task);
    let item = db.tasks().get(task).await.unwrap().unwrap();
    assert_eq!(item.owner, Owner::Person);
    assert_eq!(item.status, Status::Waiting, "under Needs you");
    assert_eq!(
        item.action.as_deref(),
        Some("Sign in to Work Calendar again in Connections")
    );
    assert_eq!(
        connections.brief_skips("morning_brief").await.unwrap(),
        ["Skipped calendar check because Work Calendar needs sign-in"]
    );

    // Looked at again after another failure: still the same one item.
    stored.failures = 2;
    db.connectors().put(&stored, app.clock_now()).await.unwrap();
    assert_eq!(connections.reconcile().await.unwrap().len(), 0);
    let again: ConnectionView = app
        .call(Call::get(&paths::connection(id)).token(&session))
        .await
        .read_as();
    assert_eq!(
        again.alert.map(|a| a.task),
        Some(task.get()),
        "one item per connection"
    );

    // Snoozed: out of sight until then, back when it ends.
    let until = app.clock_now() + jiff::SignedDuration::from_hours(2);
    let snoozed: ConnectionView = app
        .call(
            Call::patch(&paths::connection(id))
                .token(&session)
                .json(&json!({ "snoozedUntil": until.to_string() })),
        )
        .await
        .read_as();
    assert!(snoozed.alert.as_ref().is_some_and(|a| a.snoozed));
    let item = db.tasks().get(task).await.unwrap().unwrap();
    assert_eq!(
        item.status,
        Status::Todo,
        "not under Needs you while snoozed"
    );
    assert!(item.parked_until.is_some());
    let page: ConnectionsPage = app
        .call(Call::get(paths::CONNECTIONS).token(&session))
        .await
        .read_as();
    assert_eq!(page.kpis.needs_you, 0, "a snoozed one isn't counted");
    app.advance_minutes(3 * 60);
    let session = app.sign_in().await;
    assert_eq!(connections.reconcile().await.unwrap().len(), 0);
    let item = db.tasks().get(task).await.unwrap().unwrap();
    assert_eq!(item.status, Status::Waiting, "back once the snooze ended");
    assert_eq!(item.parked_until, None);
    let view: ConnectionView = app
        .call(Call::get(&paths::connection(id)).token(&session))
        .await
        .read_as();
    assert_eq!(
        view.alert.map(|a| (a.task, a.snoozed)),
        Some((task.get(), false))
    );

    // Signed in again: the item is withdrawn with a receipt.
    stored.auth = "connected".to_owned();
    stored.failures = 0;
    stored.last_error = None;
    db.connectors().put(&stored, app.clock_now()).await.unwrap();
    assert_eq!(
        connections.reconcile().await.unwrap(),
        [LifecycleEvent::Recovered(id.to_owned())]
    );
    let item = db.tasks().get(task).await.unwrap().unwrap();
    assert_eq!(item.status, Status::Done);
    let history = app.state.tasks().history_of(task).await.unwrap();
    assert!(
        history
            .iter()
            .any(|line| line.text == "Work Calendar works again: this resolved itself."),
        "{history:?}"
    );
    let recovered = frame_named(&mut events, "connection.recovered").await;
    assert!(
        recovered.contains("\"reason\":\"auth_expired\""),
        "{recovered}"
    );
    let view: ConnectionView = app
        .call(Call::get(&paths::connection(id)).token(&session))
        .await
        .read_as();
    assert_eq!(view.alert, None);
    assert_eq!(
        connections
            .brief_skips("morning_brief")
            .await
            .unwrap()
            .len(),
        0
    );
}
