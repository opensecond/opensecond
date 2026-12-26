//! Spaces and Channels own tasks, and the Goals Compass reads them: a task takes its Channel's
//! or its parent's Space, the lists filter by Space and Channel, a goal's links to Spaces,
//! Channels and subtrees move its momentum without tagging each task, a drifting top goal
//! raises a nudge until it is snoozed, and Today ranks and groups by goal and Space.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure here fails the test that called them"
)]
#![expect(
    clippy::too_many_lines,
    reason = "each test walks one flow end to end, in order"
)]

use opensecond_api::error::ErrorBody;
use opensecond_api::goals::{GoalCompass, GoalHealth, GoalLinkKind, GoalLinks};
use opensecond_api::paths;
use opensecond_api::state::State;
use opensecond_api::task_search::FoundTasks;
use opensecond_api::tasks::{Goal, Issue};
use opensecond_core::scope::Visibility;
use opensecond_core::task::{Owner, Status, TaskChange, Who};
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{Database, NewChannel, NewSpace, NewTask};
use opensecond_server::services::plan::GoalChange;
use serde_json::{Value, json};

use crate::common::{Answer, Call, TestApp, text};

/// A Space called `name` with one public Channel, `channel`.
async fn space_with_channel(app: &TestApp, name: &str, channel: &str) -> (SpaceId, RoomId) {
    let db = Database::connect(&app.url).await.unwrap();
    let space = db
        .spaces()
        .create(
            &NewSpace {
                name: name.to_owned(),
                ..NewSpace::default()
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let room = db
        .scopes()
        .create_channel(
            NewChannel {
                name: channel.to_owned(),
                space: space.id,
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    (space.id, room.id)
}

async fn goal(app: &TestApp, title: &str, rank: i64) -> i64 {
    app.state
        .plan()
        .set_goal(GoalChange {
            title: Some(title.to_owned()),
            why: Some("Made up".to_owned()),
            rank: Some(rank),
            ..GoalChange::default()
        })
        .await
        .unwrap()
        .id
        .get()
}

async fn task(app: &TestApp, new: NewTask) -> opensecond_core::task::Task {
    app.state.tasks().create(new, Who::Person).await.unwrap()
}

fn titled(title: &str) -> NewTask {
    NewTask {
        title: title.to_owned(),
        owner: Some(Owner::Person),
        ..NewTask::default()
    }
}

async fn done(app: &TestApp, id: opensecond_core::task::TaskId) {
    app.state
        .tasks()
        .update(id, TaskChange::status(Status::Done), Who::Person, None)
        .await
        .unwrap();
}

fn error(answer: &Answer) -> String {
    answer.read_as::<ErrorBody>().error
}

#[tokio::test]
pub(crate) async fn tasks_belong_to_spaces_and_channels() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let (office, launch) = space_with_channel(&app, "Office", "launch").await;

    let loose = task(&app, titled("Water the plants")).await;
    assert_eq!(loose.space, Some(SpaceId::PERSONAL));
    let made = task(
        &app,
        NewTask {
            room: Some(launch),
            ..titled("Draft the launch post")
        },
    )
    .await;
    assert_eq!((made.space, made.room), (Some(office), Some(launch)));
    let sub = task(
        &app,
        NewTask {
            parent: Some(made.id),
            ..titled("Pick the screenshots")
        },
    )
    .await;
    assert_eq!(
        sub.space,
        Some(office),
        "a subtask takes its parent's Space"
    );

    // The lists filter by Space and by Channel, and every task says where it is.
    let found: FoundTasks = app
        .call(
            Call::get(paths::TASKS)
                .query(&format!("spaceId={}", office.get()))
                .token(&session),
        )
        .await
        .read_as();
    let mut ids: Vec<i64> = found.tasks.iter().map(|t| t.id.get()).collect();
    ids.sort_unstable();
    assert_eq!(ids, [made.id.get(), sub.id.get()]);
    assert!(
        found
            .tasks
            .iter()
            .all(|t| t.space_id == Some(office.get()) && t.channel_id.is_some())
    );
    let found: FoundTasks = app
        .call(
            Call::get(paths::TASKS)
                .query(&format!("channelId={}&status=todo", launch.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(found.tasks.len(), 2);
    let personal: FoundTasks = app
        .call(Call::get(paths::TASKS).query("spaceId=1").token(&session))
        .await
        .read_as();
    assert_eq!(personal.tasks.len(), 1);
    assert_eq!(personal.tasks[0].title, "Water the plants");

    // The person moves a task to the Office's Channel: its Space follows.
    let moved = app
        .call(
            Call::patch(&format!("/api/tasks/{}", loose.id.get()))
                .token(&session)
                .json(&json!({ "channelId": launch.get() })),
        )
        .await;
    assert_eq!(moved.status, 200, "{}", moved.text);
    let moved: Issue = moved.read_as();
    assert_eq!(
        (
            moved.space_id,
            moved.channel_id.map(opensecond_api::ids::RoomId::get)
        ),
        (Some(office.get()), Some(launch.get()))
    );
    // Back to the Personal Space, out of the Channel.
    let back: Issue = app
        .call(
            Call::patch(&format!("/api/tasks/{}", loose.id.get()))
                .token(&session)
                .json(&json!({ "spaceId": 1 })),
        )
        .await
        .read_as();
    assert_eq!((back.space_id, back.channel_id), (Some(1), None));
    for (body, said) in [
        (json!({ "spaceId": 99 }), "no Space 99"),
        (json!({ "channelId": 999 }), "no Channel 999"),
        (
            json!({ "spaceId": 1, "channelId": launch.get() }),
            "is in Space",
        ),
        (json!({}), "say what changes"),
    ] {
        let refused = app
            .call(
                Call::patch(&format!("/api/tasks/{}", loose.id.get()))
                    .token(&session)
                    .json(&body),
            )
            .await;
        assert_eq!(refused.status, 400, "{body}");
        assert!(error(&refused).contains(said), "{}", refused.text);
    }

    // The app's quick add and taskSet take a Space and a Channel too.
    let added = app
        .call(Call::post(paths::SETTINGS).token(&session).json(&json!({
            "taskCreate": "Book the venue",
            "channelId": launch.get(),
        })))
        .await;
    assert_eq!(added.status, 200, "{}", added.text);
    let state: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let venue = state
        .issues
        .iter()
        .find(|t| t.title == "Book the venue")
        .unwrap();
    assert_eq!(venue.space_id, Some(office.get()));
    let set = app
        .call(Call::post(paths::SETTINGS).token(&session).json(&json!({
            "taskSet": { "id": venue.id.get(), "spaceId": 1, "channelId": null },
        })))
        .await;
    assert_eq!(set.status, 200, "{}", set.text);
    let venue = app
        .state
        .tasks()
        .issue(opensecond_core::task::TaskId::new(venue.id.get()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((venue.space_id, venue.channel_id), (Some(1), None));

    // The assistant's tools: task_create in a Channel, task_update to another Space, and the
    // tasks tool cut to a Space, with project_id still working beside them.
    let created = app
        .call_tool(
            "task_create",
            json!({ "title": "Write the changelog", "owner": "assistant", "channel_id": launch.get() }),
        )
        .await;
    assert_ne!(created.is_error, Some(true), "{}", text(&created));
    let outline = app
        .call_tool("tasks", json!({ "space_id": office.get() }))
        .await;
    let outline = text(&outline);
    assert!(outline.starts_with("Space Office"), "{outline}");
    assert!(outline.contains("Write the changelog"), "{outline}");
    assert!(
        outline.contains("  ○ "),
        "a subtask sits under its parent: {outline}"
    );
    assert!(!outline.contains("Water the plants"), "{outline}");
    let refused = app
        .call_tool(
            "task_create",
            json!({ "title": "x", "owner": "owner", "space_id": 42 }),
        )
        .await;
    assert_eq!(refused.is_error, Some(true));
    let updated = app
        .call_tool_in(
            launch,
            "task_update",
            json!({ "id": made.id.get(), "space_id": 1 }),
        )
        .await;
    assert_ne!(updated.is_error, Some(true), "{}", text(&updated));
    let after = app.state.tasks().issue(made.id).await.unwrap().unwrap();
    assert_eq!((after.space_id, after.channel_id), (Some(1), None));
    let sub_after = app.state.tasks().issue(sub.id).await.unwrap().unwrap();
    assert_eq!(sub_after.space_id, Some(1), "its subtree moves with it");
    let legacy = app
        .call_tool(
            "task_create",
            json!({ "title": "Legacy", "owner": "owner", "project_id": 0 }),
        )
        .await;
    assert_ne!(legacy.is_error, Some(true), "{}", text(&legacy));
    let overview = app.call_tool("tasks", json!({ "project_id": 0 })).await;
    assert_ne!(overview.is_error, Some(true));
}

#[tokio::test]
pub(crate) async fn goal_links_move_the_compass_without_tagging_each_task() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let (office, launch) = space_with_channel(&app, "Office", "launch").await;
    let launch_goal = goal(&app, "Launch the beta", 1).await;
    let health_goal = goal(&app, "Run a half marathon", 2).await;
    let path = format!("/api/goals/{launch_goal}/links");

    let linked = app
        .call(
            Call::post(&path)
                .token(&session)
                .json(&json!({ "targetKind": "space", "targetId": office.get() })),
        )
        .await;
    assert_eq!(linked.status, 200, "{}", linked.text);
    let linked: GoalLinks = linked.read_as();
    assert_eq!(linked.links.len(), 1);
    assert_eq!(linked.links[0].target_kind, GoalLinkKind::Space);
    assert_eq!(linked.links[0].name, "Office");

    let parent = task(&app, titled("Training plan")).await;
    let run = task(
        &app,
        NewTask {
            parent: Some(parent.id),
            ..titled("Long run")
        },
    )
    .await;
    let put = app
        .call(
            Call::put(&format!("/api/goals/{health_goal}/links"))
                .token(&session)
                .json(&json!({
                    "links": [
                        { "targetKind": "task", "targetId": parent.id.get().to_string() },
                        { "targetKind": "channel", "targetId": launch.get() },
                    ],
                })),
        )
        .await;
    assert_eq!(put.status, 200, "{}", put.text);
    let put: GoalLinks = put.read_as();
    assert_eq!(put.links.len(), 2);
    let removed: GoalLinks = app
        .call(
            Call::delete(&format!("/api/goals/{health_goal}/links"))
                .query(&format!("targetKind=channel&targetId={}", launch.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(removed.links.len(), 1);
    assert_eq!(removed.links[0].key.as_deref(), Some(parent.key().as_str()));
    let read: GoalLinks = app
        .call(Call::get(&format!("/api/goals/{health_goal}/links")).token(&session))
        .await
        .read_as();
    assert_eq!(read, removed);

    // Refusals: a kind it doesn't take, a target that isn't there, no goal, no device.
    for (call, status) in [
        (
            Call::post(&path)
                .token(&session)
                .json(&json!({ "targetKind": "project", "targetId": 1 })),
            400,
        ),
        (
            Call::post(&path)
                .token(&session)
                .json(&json!({ "targetKind": "space", "targetId": 99 })),
            400,
        ),
        (
            Call::put(&path)
                .token(&session)
                .json(&json!({ "links": [{ "targetKind": "task", "targetId": 999 }] })),
            400,
        ),
        (Call::delete(&path).token(&session), 400),
        (
            Call::post("/api/goals/99/links")
                .token(&session)
                .json(&json!({ "targetKind": "space", "targetId": 1 })),
            404,
        ),
        (
            Call::put("/api/goals/99/links")
                .token(&session)
                .json(&json!({ "links": [] })),
            404,
        ),
        (
            Call::delete("/api/goals/99/links")
                .query("targetKind=space&targetId=1")
                .token(&session),
            404,
        ),
        (Call::get("/api/goals/99/links").token(&session), 404),
        (
            Call::post(&path).json(&json!({ "targetKind": "space", "targetId": 1 })),
            401,
        ),
        (Call::put(&path).json(&json!({ "links": [] })), 401),
        (
            Call::delete(&path).query("targetKind=space&targetId=1"),
            401,
        ),
        (Call::get(&path), 401),
        (Call::get(paths::GOALS_COMPASS), 401),
    ] {
        let answer = app.call(call).await;
        assert_eq!(answer.status, status, "{}", answer.text);
    }

    // Work done in the linked Space and under the linked task moves each goal; no task was
    // tagged with either.
    let shipped = task(
        &app,
        NewTask {
            room: Some(launch),
            ..titled("Ship the beta build")
        },
    )
    .await;
    let open = task(
        &app,
        NewTask {
            space: Some(office),
            due: Some(jiff::civil::date(2030, 1, 15)),
            ..titled("Write the release notes")
        },
    )
    .await;
    done(&app, shipped.id).await;
    done(&app, run.id).await;
    let compass = app
        .call(Call::get(paths::GOALS_COMPASS).token(&session))
        .await;
    assert_eq!(compass.status, 200, "{}", compass.text);
    let compass: GoalCompass = compass.read_as();
    let launch_row = &compass.goals[0];
    assert_eq!(launch_row.id.get(), launch_goal);
    assert_eq!(launch_row.momentum.done_this_week, 1);
    assert_eq!(launch_row.momentum.weekly_trend.len(), 8);
    assert_eq!(launch_row.momentum.health, GoalHealth::Moving);
    assert_eq!(launch_row.open_tasks_count, 1, "{:?}", open.title);
    assert_eq!(
        launch_row
            .next_deadline
            .as_ref()
            .map(opensecond_api::time::Day::as_str),
        Some("2030-01-15")
    );
    let health_row = &compass.goals[1];
    assert_eq!(
        health_row.momentum.done_this_week, 2,
        "the linked task's subtree: the run, and its parent the run finished"
    );
    assert_eq!(compass.nudges, [], "every goal moved");
}

#[tokio::test]
pub(crate) async fn a_still_top_goal_raises_a_drift_nudge_until_it_is_snoozed() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let (office, _) = space_with_channel(&app, "Office", "launch").await;
    let top = goal(&app, "Launch the beta", 1).await;
    let errands = goal(&app, "Keep the house running", 2).await;
    app.state
        .tasks()
        .link_goal(
            top,
            &opensecond_api::goals::GoalLinkWrite {
                target_kind: GoalLinkKind::Space,
                target_id: office.get().to_string(),
            },
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .link_goal(
            errands,
            &opensecond_api::goals::GoalLinkWrite {
                target_kind: GoalLinkKind::Space,
                target_id: "1".to_owned(),
            },
        )
        .await
        .unwrap();
    for title in ["Groceries", "Laundry", "Fix the tap", "Pay the bills"] {
        let t = task(&app, titled(title)).await;
        done(&app, t.id).await;
    }
    task(
        &app,
        NewTask {
            space: Some(office),
            ..titled("Write the launch post")
        },
    )
    .await;

    let compass: GoalCompass = app
        .call(Call::get(paths::GOALS_COMPASS).token(&session))
        .await
        .read_as();
    assert_eq!(compass.nudges.len(), 1, "{:?}", compass.nudges);
    let nudge = &compass.nudges[0];
    assert_eq!(nudge.goal_id.get(), top, "the moving goal raises none");
    assert!(nudge.reason.contains("Launch the beta"), "{}", nudge.reason);
    assert!(nudge.reason.contains("4 steps"), "{}", nudge.reason);
    assert!(nudge.can_snooze);
    assert_eq!(compass.goals[1].momentum.done_this_week, 4);
    assert_eq!(compass.goals[1].momentum.health, GoalHealth::Moving);

    // Snoozed (a week by default): the nudge is gone.
    let snooze = format!("/api/goals/{top}/nudge/snooze");
    let snoozed = app.call(Call::post(&snooze).token(&session)).await;
    assert_eq!(snoozed.status, 200, "{}", snoozed.text);
    let snoozed: Goal = snoozed.read_as();
    assert!(snoozed.nudge_snoozed_until.is_some());
    let compass: GoalCompass = app
        .call(Call::get(paths::GOALS_COMPASS).token(&session))
        .await
        .read_as();
    assert_eq!(compass.nudges, []);
    assert!(compass.goals[0].nudge_snoozed_until.is_some());

    // A snooze that has passed hides nothing.
    let passed = app
        .call(
            Call::post(&snooze)
                .token(&session)
                .json(&json!({ "until": "2020-01-01T00:00:00Z" })),
        )
        .await;
    assert_eq!(passed.status, 200, "{}", passed.text);
    let compass: GoalCompass = app
        .call(Call::get(paths::GOALS_COMPASS).token(&session))
        .await
        .read_as();
    assert_eq!(compass.nudges.len(), 1);

    // The goal's own changes: a deadline, and its snooze cleared.
    let goal_path = format!("/api/goals/{top}");
    let patched = app
        .call(Call::patch(&goal_path).token(&session).json(&json!({
            "deadline": "2031-03-01",
            "nudgeSnoozedUntil": null,
            "short": "Beta",
        })))
        .await;
    assert_eq!(patched.status, 200, "{}", patched.text);
    let patched: Goal = patched.read_as();
    assert_eq!(
        patched
            .deadline
            .as_ref()
            .map(opensecond_api::time::Day::as_str),
        Some("2031-03-01")
    );
    assert_eq!(patched.nudge_snoozed_until, None);
    assert_eq!(patched.short.as_deref(), Some("Beta"));

    for (call, status) in [
        (
            Call::patch(&goal_path)
                .token(&session)
                .json(&json!({ "deadline": "soon" })),
            400,
        ),
        (
            Call::post(&snooze)
                .token(&session)
                .json(&json!({ "until": "later" })),
            400,
        ),
        (
            Call::patch("/api/goals/99")
                .token(&session)
                .json(&json!({})),
            404,
        ),
        (
            Call::post("/api/goals/99/nudge/snooze").token(&session),
            404,
        ),
        (Call::patch(&goal_path).json(&json!({})), 401),
        (Call::post(&snooze), 401),
    ] {
        let answer = app.call(call).await;
        assert_eq!(answer.status, status, "{}", answer.text);
    }

    // The assistant's goal_set sets a deadline and links; plan shows the compass.
    let set = app
        .call_tool(
            "goal_set",
            json!({ "id": errands, "deadline": "2031-06-30", "links": [{ "kind": "space", "id": 1 }] }),
        )
        .await;
    assert_ne!(set.is_error, Some(true), "{}", text(&set));
    assert!(text(&set).contains("1 link(s)"), "{}", text(&set));
    let plan = app.call_tool("plan", json!({})).await;
    let plan: Value = serde_json::from_str(text(&plan)).unwrap();
    assert_eq!(plan["compass"]["goals"][1]["deadline"], "2031-06-30");
    let dropped = app.call_tool("goal_drop", json!({ "id": errands })).await;
    assert_ne!(dropped.is_error, Some(true));
    assert!(
        app.state.tasks().goal_links(errands).await.is_err(),
        "its links went with it"
    );
}

#[tokio::test]
pub(crate) async fn today_ranks_by_goal_and_groups_by_space() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let (office, _) = space_with_channel(&app, "Office", "launch").await;
    let top = goal(&app, "Launch the beta", 1).await;
    app.state
        .tasks()
        .link_goal(
            top,
            &opensecond_api::goals::GoalLinkWrite {
                target_kind: GoalLinkKind::Space,
                target_id: office.get().to_string(),
            },
        )
        .await
        .unwrap();
    let for_goal = task(
        &app,
        NewTask {
            space: Some(office),
            ..titled("Write the launch post")
        },
    )
    .await;
    let loose = task(&app, titled("Sort the photos")).await;
    let shipped = task(
        &app,
        NewTask {
            space: Some(office),
            ..titled("Ship the beta build")
        },
    )
    .await;
    done(&app, shipped.id).await;

    let state: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let today: Vec<i64> = state.today.iter().map(|id| id.get()).collect();
    assert!(today.contains(&for_goal.id.get()), "{today:?}");
    assert!(
        !today.contains(&loose.id.get()),
        "work for no goal waits: {today:?}"
    );
    assert_eq!(state.today_spaces.len(), 1);
    assert_eq!(state.today_spaces[0].space_id, office.get());
    assert_eq!(state.today_spaces[0].name, "Office");
    let issue = state
        .issues
        .iter()
        .find(|t| t.id.get() == for_goal.id.get())
        .unwrap();
    assert!(issue.score > 0.0);

    // The week's ring and the weekly report count the linked Space's finished task.
    let goal_row = state.goals.iter().find(|g| g.id.get() == top).unwrap();
    assert_eq!(goal_row.week.by(Owner::Person.as_str()), 1);
    let report = state.report.unwrap();
    assert_eq!(report.goals[0].done, 1);
    let line = report
        .done
        .iter()
        .find(|d| d.title == "Ship the beta build")
        .unwrap();
    assert_eq!(line.space.as_deref(), Some("Office"));
    let todo = state
        .todos
        .iter()
        .find(|t| t.id.get() == for_goal.id.get())
        .unwrap();
    assert_eq!(
        todo.goal.map(opensecond_api::ids::GoalId::get),
        Some(top),
        "the goal it serves through its Space"
    );
}
