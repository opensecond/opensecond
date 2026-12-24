//! Live activities on the iPhones' lock screens: the routes that take their tokens, the pushes
//! a task's work sends through a fake APNs (its start, its steps, its ask and its end), and what
//! the real sender puts in front of Apple.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure here fails the test that called them"
)]

use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_api::live_activity::LiveActivityRegistration;
use opensecond_api::paths;
use opensecond_core::live_activity::{
    LiveActivityAttributes, LiveActivityEvent, LiveActivityPush, LiveActivityState,
    LiveActivityStatus,
};
use opensecond_core::push::{ApnsDevice, ApnsEnv};
use opensecond_core::room_notifications::{
    NotificationMode, NotificationPreview, RoomNotificationPrefs,
};
use opensecond_core::session::Session;
use opensecond_core::task::ask::OptionIn;
use opensecond_core::task::plan::{Edit, NewStep, StepRef, StepState};
use opensecond_core::task::{Owner, Status, TaskChange, TaskId, Who};
use opensecond_core::{DeviceId, MessageId, RoomId};
use opensecond_db::{Database, NewTask};
use opensecond_plugin_sdk::{TurnCompletedEvent, TurnOutcome};
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use opensecond_server::services::push::Delivery;
use opensecond_server::services::push::apns::{self, PRODUCTION_HOST};
use opensecond_server::services::tasks::AskInput;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::common::{Call, TestApp};
use crate::fake_push::FakePush;

/// A made-up live activity token: 160 hex digits of `digit`.
fn token(digit: char) -> String {
    digit.to_string().repeat(160)
}

/// An app that keeps plans, its fake APNs, and a signed-in iPhone that takes live activities.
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
                env: Some("production".to_owned()),
            },
            device,
        )
        .await
        .unwrap();
}

/// A task of the assistant's, marked as worked on, with a plan of `titles` whose first step is
/// under way.
async fn worked_on(app: &TestApp, title: &str, titles: &[&str]) -> TaskId {
    let tasks = app.state.tasks();
    let id = tasks
        .create(
            NewTask {
                title: title.to_owned(),
                owner: Some(Owner::Assistant),
                body: Some("Do it.".to_owned()),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap()
        .id;
    tasks
        .update(
            id,
            TaskChange::status(Status::Working),
            Who::Assistant,
            None,
        )
        .await
        .unwrap();
    let steps = titles
        .iter()
        .enumerate()
        .map(|(at, title)| NewStep {
            title: (*title).to_owned(),
            state: Some(if at == 0 {
                StepState::Doing
            } else {
                StepState::Todo
            }),
            ..NewStep::default()
        })
        .collect();
    tasks
        .set_plan(id, steps, None, Who::Assistant)
        .await
        .unwrap();
    id
}

async fn step(app: &TestApp, task: TaskId, title: &str, state: StepState) {
    app.state
        .tasks()
        .edit_plan(
            task,
            Edit {
                step: Some(StepRef::Title(title.to_owned())),
                state: Some(state),
                ..Edit::default()
            },
            None,
            Who::Assistant,
        )
        .await
        .unwrap();
}

async fn ask(app: &TestApp, task: TaskId) {
    app.state
        .tasks()
        .ask(
            task,
            AskInput {
                question: "Deploy to production now?".to_owned(),
                options: vec![
                    OptionIn::Plain("Yes".to_owned()),
                    OptionIn::Plain("No".to_owned()),
                ],
                action: Some("Approve production deploy".to_owned()),
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
}

/// The pushes sent since the last look: each one's token (its first digit), event, status and
/// step, and whether it is urgent.
fn sent(apns: &FakePush) -> Vec<(char, &'static str, &'static str, Option<String>, bool)> {
    apns.take_live()
        .into_iter()
        .map(|(device, push)| {
            let event = match push.event {
                LiveActivityEvent::Start(_) => "start",
                LiveActivityEvent::Update => "update",
                LiveActivityEvent::End { .. } => "end",
            };
            (
                device.token.chars().next().unwrap(),
                event,
                push.state.status.as_str(),
                push.state.step,
                push.urgent,
            )
        })
        .collect()
}

#[tokio::test]
pub(crate) async fn a_phone_registers_and_forgets_its_live_activity_tokens() {
    let (app, apns, session) = app().await;
    let task = worked_on(&app, "API Migration", &["Measure", "Ship"]).await;
    for body in [
        json!({ "token": token('b') }),
        json!({ "token": token('c'), "activityKey": format!("task-{}", task.get()), "env": "production" }),
    ] {
        let kept = app
            .call(Call::post(paths::LIVE_ACTIVITY).token(&session).json(&body))
            .await;
        assert_eq!(kept.status, 200, "{}", kept.text);
        assert_eq!(kept.read_as::<OkReply>(), OkReply::OK);
    }
    // The activity's token is sent what the task is doing now.
    app.state.live_activities().send_due().await;
    assert_eq!(
        sent(&apns),
        [('c', "update", "working", Some("Measure".to_owned()), false)]
    );

    // Taken off the screen, it isn't started there again while the work goes on.
    let gone = app
        .call(
            Call::delete(paths::LIVE_ACTIVITY)
                .query(&format!("activityKey=task-{}", task.get()))
                .token(&session),
        )
        .await;
    assert_eq!(gone.status, 200, "{}", gone.text);
    step(&app, task, "Measure", StepState::Done).await;
    app.state.live_activities().task_changed(task).await;
    assert_eq!(sent(&apns), []);

    // With no token at all, nothing is started for any task.
    let all = app
        .call(Call::delete(paths::LIVE_ACTIVITY).token(&session))
        .await;
    assert_eq!(all.status, 200);
    let other = worked_on(&app, "Northstar", &["One"]).await;
    app.state.live_activities().task_changed(other).await;
    assert_eq!(sent(&apns), []);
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

#[tokio::test]
async fn a_task_s_activity_starts_moves_along_waits_and_ends() {
    let (app, apns, session) = app().await;
    let live = app.state.live_activities();
    let task = worked_on(&app, "API Migration", &["Measure", "Cache", "Ship"]).await;

    let report = live.task_changed(task).await;
    assert_eq!(report.delivered, 1);
    let started = apns.take_live();
    let (device, push) = &started[0];
    assert_eq!(device.token, token('a'), "the start token");
    assert_eq!(device.env, ApnsEnv::Production);
    let LiveActivityEvent::Start(attributes) = &push.event else {
        panic!("a start: {push:?}");
    };
    assert_eq!(attributes.task, Some(task));
    assert_eq!(attributes.agent_name, "OpenSecond");
    assert_eq!(push.state.title, "API Migration");
    assert_eq!(push.state.steps, Some((0, 3)));
    assert_eq!(push.state.step.as_deref(), Some("Measure"));

    // Until the phone gives the activity's token there is nothing to update, and no second
    // start.
    step(&app, task, "Measure", StepState::Done).await;
    live.task_changed(task).await;
    assert_eq!(sent(&apns), []);

    // Its token arrives: it is sent where the work is by now.
    register(
        &app,
        session.device,
        Some(&format!("task-{}", task.get())),
        'b',
    )
    .await;
    live.send_due().await;
    assert_eq!(
        sent(&apns),
        [('b', "update", "working", Some("Cache".to_owned()), false)]
    );

    // Steps that follow each other quickly wait, and go out as one.
    step(&app, task, "Cache", StepState::Done).await;
    live.task_changed(task).await;
    step(&app, task, "Ship", StepState::Doing).await;
    live.task_changed(task).await;
    live.send_due().await;
    assert_eq!(sent(&apns), [], "not their turn yet");
    app.advance_minutes(1);
    live.send_due().await;
    assert_eq!(
        sent(&apns),
        [('b', "update", "working", Some("Ship".to_owned()), false)]
    );
    live.task_changed(task).await;
    assert_eq!(sent(&apns), [], "nothing new to show");

    // An ask doesn't wait.
    ask(&app, task).await;
    live.task_changed(task).await;
    assert_eq!(
        sent(&apns),
        [(
            'b',
            "update",
            "waiting",
            Some("Approve production deploy".to_owned()),
            true
        )]
    );

    app.state
        .tasks()
        .done(task, "Shipped.", Who::Assistant)
        .await
        .unwrap();
    live.task_changed(task).await;
    let ended = apns.take_live();
    assert_eq!(ended.len(), 1);
    let push = &ended[0].1;
    assert_eq!(push.state.status, LiveActivityStatus::Done);
    assert_eq!(push.state.steps, Some((3, 3)));
    let LiveActivityEvent::End { dismiss_at } = push.event else {
        panic!("an end: {push:?}");
    };
    assert!(dismiss_at > push.at, "it stays a while");
    live.task_changed(task).await;
    assert_eq!(sent(&apns), [], "it ended once");
}

#[tokio::test]
async fn the_loop_follows_the_tasks_and_stops_when_told() {
    let (app, apns, _session) = app().await;
    let stop = CancellationToken::new();
    let running = tokio::spawn(
        app.state
            .live_activities()
            .clone()
            .keep_sending(stop.clone()),
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    worked_on(&app, "API Migration", &["Measure"]).await;
    let mut started = Vec::new();
    for _ in 0..100 {
        started.extend(sent(&apns));
        if !started.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(started.len(), 1, "one start: {started:?}");
    assert_eq!(started[0].1, "start");
    stop.cancel();
    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_token_that_is_gone_is_forgotten_and_a_failed_start_is_tried_again() {
    let (app, apns, session) = app().await;
    let live = app.state.live_activities();
    let task = worked_on(&app, "API Migration", &["Measure", "Ship"]).await;
    let key = format!("task-{}", task.get());

    apns.answer(
        &token('a'),
        Delivery::Failed("APNs answered 500".to_owned()),
    );
    let report = live.task_changed(task).await;
    assert_eq!((report.delivered, report.failed), (0, 1));
    apns.answer(&token('a'), Delivery::Delivered);
    assert_eq!(live.task_changed(task).await.delivered, 1);

    // The activity's own token is gone: the phone took it off its screen.
    register(&app, session.device, Some(&key), 'b').await;
    apns.answer(&token('b'), Delivery::Gone);
    assert_eq!(live.send_due().await.forgotten, 1);
    apns.take_live();
    ask(&app, task).await;
    live.task_changed(task).await;
    assert_eq!(sent(&apns), [], "neither updated nor started again");

    // The start token is gone: the app is off the phone.
    apns.answer(&token('a'), Delivery::Gone);
    let other = worked_on(&app, "Northstar", &["One"]).await;
    assert_eq!(live.task_changed(other).await.forgotten, 1);
    apns.take_live();
    live.task_changed(other).await;
    assert_eq!(sent(&apns), []);
}

#[tokio::test]
async fn a_phone_is_started_three_at_most_and_none_once_signed_out() {
    let (app, apns, session) = app().await;
    let live = app.state.live_activities();
    let mut tasks = Vec::new();
    for title in ["One", "Two", "Three", "Four"] {
        let task = worked_on(&app, title, &["Step"]).await;
        live.task_changed(task).await;
        tasks.push(task);
    }
    assert_eq!(sent(&apns).len(), 3);
    // One of them ends: there is room for the fourth at its next change.
    app.state
        .tasks()
        .done(tasks[0], "Done.", Who::Assistant)
        .await
        .unwrap();
    live.task_changed(tasks[0]).await;
    live.task_changed(tasks[3]).await;
    assert_eq!(sent(&apns).len(), 1);

    let revoked = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "authRevoke": session.device.get() })),
        )
        .await;
    assert_eq!(revoked.status, 200, "{}", revoked.text);
    let task = worked_on(&app, "Five", &["Step"]).await;
    live.task_changed(task).await;
    live.task_changed(tasks[1]).await;
    assert_eq!(sent(&apns), []);
}

#[tokio::test]
async fn a_room_s_preferences_hold_a_start_back_and_hide_its_words() {
    let (app, apns, _session) = app().await;
    let live = app.state.live_activities();
    let db = Database::connect(&app.url).await.unwrap();
    let prefs = db.room_notifications();
    let set = async |prefs_now: RoomNotificationPrefs| {
        prefs
            .upsert(RoomId::MAIN, &prefs_now, app.clock_now())
            .await
            .unwrap();
    };
    set(RoomNotificationPrefs {
        mode: NotificationMode::Muted,
        ..RoomNotificationPrefs::default()
    })
    .await;
    let task = worked_on(&app, "API Migration", &["Measure"]).await;
    live.task_changed(task).await;
    assert_eq!(sent(&apns), [], "muted");

    set(RoomNotificationPrefs {
        preview: NotificationPreview::Hidden,
        ..RoomNotificationPrefs::default()
    })
    .await;
    live.task_changed(task).await;
    let started = apns.take_live();
    let state = &started[0].1.state;
    assert_eq!((state.title.as_str(), &state.step), ("OpenSecond", &None));
    assert_eq!(state.steps, Some((0, 1)));
}

#[tokio::test]
async fn a_room_s_turn_ends_the_activity_its_phone_shows() {
    let (app, apns, session) = app().await;
    let live = app.state.live_activities();
    let turn = |outcome, reply: Option<&str>| TurnCompletedEvent {
        room: RoomId::MAIN,
        prompt_message_id: MessageId::new(1),
        reply_message_id: None,
        outcome,
        reply_preview: reply.map(str::to_owned),
        tool_count: 0,
        completed_at: app.clock_now(),
        usage: None,
        author_is_guest: false,
    };
    live.turn_completed(&turn(TurnOutcome::Replied, Some("Hi")))
        .await;
    assert_eq!(sent(&apns), [], "no phone shows it");

    // The turn was over before the phone gave the token.
    register(&app, session.device, Some("room-1"), 'b').await;
    live.send_due().await;
    assert_eq!(sent(&apns), [('b', "end", "done", None, true)]);

    register(&app, session.device, Some("room-1"), 'b').await;
    live.turn_completed(&turn(
        TurnOutcome::Replied,
        Some("**Done**: the payload is 40% smaller"),
    ))
    .await;
    assert_eq!(
        sent(&apns),
        [(
            'b',
            "end",
            "done",
            Some("Done: the payload is 40% smaller".to_owned()),
            true
        )]
    );
}

/// A push of `event`.
fn push(event: LiveActivityEvent, status: LiveActivityStatus, urgent: bool) -> LiveActivityPush {
    LiveActivityPush {
        event,
        state: LiveActivityState {
            title: "API Migration".to_owned(),
            step: Some("Measure /api/state payload & cache".to_owned()),
            status,
            steps: Some((3, 7)),
        },
        at: Timestamp::from_second(1_800_000_000).unwrap(),
        urgent,
    }
}

#[test]
fn apple_gets_what_the_app_s_attributes_type_decodes() {
    let start = push(
        LiveActivityEvent::Start(LiveActivityAttributes {
            room: RoomId::new(4),
            thread: Some(RoomId::new(9)),
            task: Some(TaskId::new(12)),
            channel_title: "Northstar".to_owned(),
            agent_name: "Scout".to_owned(),
        }),
        LiveActivityStatus::Working,
        true,
    );
    let state = json!({
        "title": "API Migration",
        "stepTitle": "Measure /api/state payload & cache",
        "status": "working",
        "stepsDone": 3,
        "stepsTotal": 7,
        "updatedAtEpochSeconds": 1_800_000_000,
    });
    assert_eq!(
        apns::live_activity_payload(&start),
        json!({
            "aps": {
                "timestamp": 1_800_000_000,
                "event": "start",
                "content-state": state,
                "attributes-type": "OpenSecondActivityAttributes",
                "attributes": {
                    "roomId": 4,
                    "threadId": "9",
                    "taskId": 12,
                    "channelTitle": "Northstar",
                    "agentName": "Scout",
                    "deepLinkUrl": "opensecond://chat?room=9",
                },
                "input-push-token": 1,
                "relevance-score": 50,
                "stale-date": 1_800_003_600,
                "alert": {
                    "title": "API Migration",
                    "body": "Measure /api/state payload & cache",
                },
            },
        })
    );
    let update = push(
        LiveActivityEvent::Update,
        LiveActivityStatus::Working,
        false,
    );
    assert_eq!(
        apns::live_activity_payload(&update),
        json!({
            "aps": {
                "timestamp": 1_800_000_000,
                "event": "update",
                "content-state": state,
                "relevance-score": 50,
                "stale-date": 1_800_003_600,
            },
        })
    );
    let mut end = push(
        LiveActivityEvent::End {
            dismiss_at: Timestamp::from_second(1_800_000_900).unwrap(),
        },
        LiveActivityStatus::Done,
        true,
    );
    end.state.step = None;
    end.state.steps = None;
    assert_eq!(
        apns::live_activity_payload(&end),
        json!({
            "aps": {
                "timestamp": 1_800_000_000,
                "event": "end",
                "content-state": {
                    "title": "API Migration",
                    "status": "done",
                    "updatedAtEpochSeconds": 1_800_000_000,
                },
                "relevance-score": 25,
                "dismissal-date": 1_800_000_900,
            },
        })
    );
}

#[test]
fn apple_gets_it_on_the_live_activity_topic_with_the_priority_it_needs() {
    let device = ApnsDevice {
        token: token('a'),
        env: ApnsEnv::Production,
    };
    let end = LiveActivityEvent::End {
        dismiss_at: Timestamp::from_second(1_800_000_900).unwrap(),
    };
    for (push, priority) in [
        (
            push(
                LiveActivityEvent::Update,
                LiveActivityStatus::Working,
                false,
            ),
            "5",
        ),
        (
            push(LiveActivityEvent::Update, LiveActivityStatus::Waiting, true),
            "10",
        ),
        (push(end, LiveActivityStatus::Done, false), "10"),
    ] {
        let request =
            apns::live_activity_request(&device, "ai.opensecond.mobile", "jwt", &push).unwrap();
        assert_eq!(
            request.uri().to_string(),
            format!("{PRODUCTION_HOST}/3/device/{}", token('a'))
        );
        assert_eq!(request.version(), axum::http::Version::HTTP_2);
        let header = |name: &str| request.headers()[name].to_str().unwrap().to_owned();
        assert_eq!(header("authorization"), "bearer jwt");
        assert_eq!(header("apns-push-type"), "liveactivity");
        assert_eq!(
            header("apns-topic"),
            "ai.opensecond.mobile.push-type.liveactivity"
        );
        assert_eq!(header("apns-priority"), priority);
    }
}
