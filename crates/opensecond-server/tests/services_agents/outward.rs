//! Outward steps of a lead: held until the owner's words cover them (their request naming the
//! step, their OK relayed or tapped, a tapped card whose words name it), or let through in a
//! repository the installation always lets through; the OK ends with the job.

use std::sync::Arc;

use opensecond_api::work_items::RevertBeforeShipRequest;
use opensecond_core::RoomId;
use opensecond_core::task::ask::OptionIn;
use opensecond_core::task::{Status, TaskChange, TaskId, Who};
use opensecond_server::services::guard::{GuardConfig, NoJudge};
use opensecond_server::services::tasks::AskInput;
use opensecond_server::services::work_items::WorkItemCaller;

use crate::guard_common::{FakeJudge, FakeRemotes, guard_app, say, task};

#[tokio::test]
async fn the_owners_request_naming_it_covers_a_merge_and_their_ok_ends_with_the_job() {
    let remotes = FakeRemotes(vec![("/srv/app".to_owned(), "owner/app".to_owned())]);
    let config = GuardConfig {
        always_merge: vec!["owner/app".to_owned()],
        ..GuardConfig::default()
    };
    let app = guard_app(Arc::new(NoJudge), Arc::new(remotes), config).await;
    let guard = app.state.guard();

    let named = say(
        &app,
        RoomId::MAIN,
        true,
        "fix the importer, merge it and deploy",
    )
    .await;
    let fix = task(&app, "the importer fix", Some(named)).await;
    let covered = guard.covered_by(fix).await.unwrap().unwrap();
    assert!(
        covered.starts_with(&format!("their request for {} at ", fix.key())),
        "{covered}"
    );
    assert!(covered.ends_with("(\"merge\")"), "{covered}");
    assert_eq!(
        guard.hold_outward(fix, "git push", "/").await.unwrap(),
        None
    );

    let plain = say(&app, RoomId::MAIN, true, "look into the slow page").await;
    let study = task(&app, "the slow page", Some(plain)).await;
    assert_eq!(guard.covered_by(study).await.unwrap(), None);
    let held = guard
        .hold_outward(study, "cd /tmp && git push", "/")
        .await
        .unwrap();
    assert!(held.is_some_and(|w| w.starts_with("Outward actions")));
    assert_eq!(
        guard
            .hold_outward(study, "cd /srv/app && git push", "/")
            .await
            .unwrap(),
        None,
        "a repository always let through"
    );
    assert_eq!(
        guard.hold_outward(study, "git status", "/").await.unwrap(),
        None
    );

    guard
        .outward_ok(study, "their OK relayed at 10:00")
        .await
        .unwrap();
    assert_eq!(
        guard.covered_by(study).await.unwrap().as_deref(),
        Some("their OK relayed at 10:00")
    );
    app.state
        .tasks()
        .update(study, TaskChange::status(Status::Done), Who::Person, None)
        .await
        .unwrap();
    guard.outward_ended(study).await.unwrap();
    assert_eq!(
        guard.covered_by(study).await.unwrap(),
        None,
        "a reopened job asks again"
    );
}

#[tokio::test]
async fn a_command_the_rules_cannot_read_goes_to_the_assistant_before_the_owner() {
    let judge = Arc::new(FakeJudge::default());
    *judge.answer.lock().unwrap() =
        Some(r#"{"reads_only": true, "why": "it prints a report"}"#.to_owned());
    let app = guard_app(
        judge.clone(),
        Arc::new(FakeRemotes::default()),
        GuardConfig::default(),
    )
    .await;
    let guard = app.state.guard();
    let plain = say(&app, RoomId::MAIN, true, "look into the slow page").await;
    let study = task(&app, "the slow page", Some(plain)).await;
    let prompts = || judge.prompts.lock().unwrap().clone();

    // Read-only by the rules: no one is asked.
    let reads = r#"python3 -c "import json,sys; print(json.load(sys.stdin)['n'])""#;
    assert_eq!(guard.hold_outward(study, reads, "/").await.unwrap(), None);
    assert_eq!(prompts(), Vec::<String>::new());

    // A script the rules can't read: the assistant reads it as only reading, and it runs.
    let script = "python3 tools/report.py --since 2026-11-01";
    assert_eq!(
        guard.hold_outward(study, script, "/srv/app").await.unwrap(),
        None
    );
    assert_eq!(prompts().len(), 1);
    assert!(prompts()[0].contains(script), "{}", prompts()[0]);
    assert!(prompts()[0].contains("inline code or a script"));
    // Run again, it isn't read again.
    assert_eq!(
        guard.hold_outward(study, script, "/srv/app").await.unwrap(),
        None
    );
    assert_eq!(prompts().len(), 1);

    // A push the rules know: the owner's, never the assistant's.
    let held = guard.hold_outward(study, "git push", "/").await.unwrap();
    assert!(held.is_some_and(|w| w.starts_with("Outward actions")));
    let held = guard
        .hold_outward(study, "python3 -c 'print(1)' && npm publish", "/")
        .await
        .unwrap();
    assert!(held.is_some());
    assert_eq!(prompts().len(), 1, "no judge for a known outward step");

    // The assistant says no, or doesn't answer: the owner is asked.
    *judge.answer.lock().unwrap() =
        Some(r#"{"reads_only": false, "why": "it uploads"}"#.to_owned());
    assert!(
        guard
            .hold_outward(study, "./sync.sh", "/srv/app")
            .await
            .unwrap()
            .is_some()
    );
    *judge.answer.lock().unwrap() = None;
    assert!(
        guard
            .hold_outward(study, "python3 other.py", "/")
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        guard
            .hold_outward(study, "python3 other.py", "/")
            .await
            .unwrap()
            .is_some(),
        "no answer isn't kept as a verdict"
    );
    assert_eq!(prompts().len(), 4);
}

#[tokio::test]
async fn with_no_judge_a_command_the_rules_cannot_read_asks_the_owner() {
    let app = guard_app(
        Arc::new(NoJudge),
        Arc::new(FakeRemotes::default()),
        GuardConfig::default(),
    )
    .await;
    let guard = app.state.guard();
    let plain = say(&app, RoomId::MAIN, true, "look into the slow page").await;
    let study = task(&app, "the slow page", Some(plain)).await;
    assert!(
        guard
            .hold_outward(study, "./sync.sh", "/")
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        guard
            .hold_outward(study, "grep -rn TODO src | head", "/")
            .await
            .unwrap(),
        None
    );
}

/// The worker's card on `task` asking `question` with `options`, answered `choice` by the owner.
#[expect(
    clippy::unwrap_used,
    reason = "a test helper: a failure here fails the test that called it"
)]
async fn tapped(
    app: &crate::common::TestApp,
    task: TaskId,
    question: &str,
    options: &[&str],
    choice: &str,
) {
    let card = AskInput {
        question: question.to_owned(),
        options: options
            .iter()
            .map(|option| OptionIn::Plain((*option).to_owned()))
            .collect(),
        action: Some("Pick one".to_owned()),
        ..AskInput::default()
    };
    app.state
        .tasks()
        .ask(task, card, Who::Worker)
        .await
        .unwrap();
    app.state.tasks().decide(task, choice).await.unwrap();
}

#[tokio::test]
async fn a_tapped_card_whose_words_name_the_push_covers_it_until_the_job_ends() {
    let app = guard_app(
        Arc::new(NoJudge),
        Arc::new(FakeRemotes(Vec::new())),
        GuardConfig::default(),
    )
    .await;
    let guard = app.state.guard();

    // The owner's request named no push; the worker asks, and the option the owner taps says
    // "then push and finish": that one OK is the job's, the push included.
    let asked = say(
        &app,
        RoomId::MAIN,
        true,
        "redesign the blog for reading papers",
    )
    .await;
    let site = task(&app, "the blog redesign", Some(asked)).await;
    assert_eq!(guard.covered_by(site).await.unwrap(), None);
    let yes = "Yes: add an allow entry for the public name to the guard's rules, re-run the \
               checks, then push and finish";
    tapped(
        &app,
        site,
        "Allow only the exact public name, so the guard still catches the rest. This changes \
         your guard's rules, so it needs your own OK.",
        &[yes, "No: keep the name out of the site"],
        yes,
    )
    .await;
    let covered = guard.covered_by(site).await.unwrap().unwrap();
    assert!(
        covered.starts_with("your Yes: add an allow entry"),
        "{covered}"
    );
    assert!(covered.ends_with("(\"push\")"), "{covered}");
    assert_eq!(
        guard
            .hold_outward(site, "cd /tmp && git push origin main", "/")
            .await
            .unwrap(),
        None,
        "no second card for the push"
    );
    let history = app.state.tasks().history_of(site).await.unwrap();
    assert!(
        history.iter().any(|h| h
            .text
            .starts_with("Push, merge and deploy OK'd (your Yes: add")),
        "{history:?}"
    );

    // A card that only mentions a push in passing, answered yes: the job's grant, not the push.
    let tidy = task(&app, "the previews' tidy-up", None).await;
    tapped(
        &app,
        tidy,
        "I pushed the branch. Clean up the old previews?",
        &["Yes", "No"],
        "Yes",
    )
    .await;
    assert!(guard.job_grant(tidy).await.unwrap().is_some());
    assert_eq!(guard.covered_by(tidy).await.unwrap(), None);
    assert!(
        guard
            .hold_outward(tidy, "cd /tmp && git push", "/")
            .await
            .unwrap()
            .is_some()
    );

    // A card asking for the push, answered yes, covers it too.
    let ship = task(&app, "the release", None).await;
    tapped(
        &app,
        ship,
        "Push it to main now?",
        &["Yes", "Not yet"],
        "Yes",
    )
    .await;
    assert!(guard.covered_by(ship).await.unwrap().is_some());

    // The OK ends with the job: closed and reopened, it asks again.
    app.state
        .tasks()
        .update(site, TaskChange::status(Status::Done), Who::Person, None)
        .await
        .unwrap();
    guard.outward_ended(site).await.unwrap();
    app.state
        .work_items()
        .revert_before_ship(
            &site.key(),
            RevertBeforeShipRequest::default(),
            &WorkItemCaller::HumanOwner { device_id: None },
            None,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .update(site, TaskChange::status(Status::Todo), Who::Person, None)
        .await
        .unwrap();
    assert_eq!(guard.covered_by(site).await.unwrap(), None);
}

#[tokio::test]
async fn guard_desk_wake_routes_task_events_to_project_room_and_falls_back_to_main() {
    use opensecond_core::task::Owner;
    use opensecond_core::task::board::ProjectChange;
    use opensecond_db::NewTask;
    use opensecond_server::services::browser::desk::TaskDesk as _;
    use opensecond_server::services::guard::desk::GuardDesk;

    let app = guard_app(
        Arc::new(NoJudge),
        Arc::new(FakeRemotes::default()),
        GuardConfig::default(),
    )
    .await;
    let db = crate::guard_common::db(&app).await;
    let now = app.clock_now();

    let project = db
        .projects()
        .set(
            None,
            ProjectChange {
                name: Some("Lantern".to_owned()),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
    let project_room = db.rooms().create("Lantern", now).await.unwrap().id;
    assert!(
        db.rooms()
            .set_project(project_room, Some(project))
            .await
            .unwrap()
    );

    let project_task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Lantern task".to_owned(),
                owner: Some(Owner::Assistant),
                pid: Some(project),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap()
        .id;
    let plain_task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Unscoped task".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap()
        .id;

    let desk = GuardDesk(app.state.guard().clone());
    desk.wake(
        "browser",
        "Owner handed browser back".to_owned(),
        Some(project_task.get()),
    )
    .await;

    let project_events = db.events().waiting(project_room, 50).await.unwrap();
    assert_eq!(project_events.len(), 1);
    assert_eq!(project_events[0].kind, "browser");
    assert_eq!(project_events[0].text, "Owner handed browser back");
    assert!(
        db.events()
            .waiting(RoomId::MAIN, 50)
            .await
            .unwrap()
            .is_empty(),
        "project-room guard wake must not pollute RoomId::MAIN"
    );

    desk.wake("ask", "No project".to_owned(), Some(plain_task.get()))
        .await;
    desk.wake("chrome", "Global".to_owned(), None).await;
    desk.wake("browser", "Missing".to_owned(), Some(999_999))
        .await;

    let main_events = db.events().waiting(RoomId::MAIN, 50).await.unwrap();
    assert_eq!(main_events.len(), 3);
    assert_eq!(
        db.events().waiting(project_room, 50).await.unwrap().len(),
        1
    );
}
