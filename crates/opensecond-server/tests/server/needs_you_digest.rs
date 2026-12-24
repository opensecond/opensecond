//! Integration tests for Needs You 3-tier urgency push routing, single 30-minute `Now` nudges,
//! and the rate-limited 1-hour `#general` digest rollup card.

use jiff::SignedDuration;
use opensecond_api::chat::MessageBlock;
use opensecond_api::execution::AttentionSurface;
use opensecond_api::needs_you::UrgencyTier;
use opensecond_api::paths;
use opensecond_api::state::State;
use opensecond_api::task_filter::TaskState;
use opensecond_api::work::WorkState;
use opensecond_core::Clock as _;
use opensecond_core::agents::AgentId;
use opensecond_core::approvals::ActionKind;
use opensecond_core::message::HistoryQuery;
use opensecond_core::room_notifications::{NotificationPriority, NotificationSound};
use opensecond_core::task::ask::OptionIn;
use opensecond_core::task::{Owner, Status, TaskChange, Who};
use opensecond_db::{Database, NewTask};
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use opensecond_server::services::approvals::{Asked, StepAsk};
use opensecond_server::services::needs_you_digest::NeedsYouDigestService;
use opensecond_server::services::tasks::AskInput;
use serde_json::json;

use crate::common::{Call, TestApp};
use crate::fake_push::FakePush;

fn iphone(digit: char) -> String {
    digit.to_string().repeat(64)
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end timeline test across quiet, soon, now tiers, 30m nudge, and 1h rollup"
)]
async fn urgency_tiers_route_push_nudge_once_at_30m_and_post_hourly_general_rollup() {
    let (apns, _fcm, senders) = FakePush::pair();
    let app = TestApp::with_push(AuthMode::Enforce, senders).await;
    let session = app.sign_in().await;

    // Register an iPhone so push delivery is exercised.
    let reg = app
        .call(
            Call::post(paths::DEVICES)
                .token(&session)
                .json(&json!({ "token": iphone('c'), "env": "production" })),
        )
        .await;
    assert_eq!(reg.status, 200);

    // Create a `#general` room for the hourly rollup.
    let general = app
        .state
        .rooms()
        .store()
        .create("general", app.clock.now())
        .await
        .unwrap();

    let digest = NeedsYouDigestService::from_state(&app.state);

    // Empty state: zero digest messages, zero nudges.
    let empty_report = digest.tick().await.unwrap();
    assert_eq!(empty_report.nudges_sent, 0);
    assert!(!empty_report.digest_posted);
    assert_eq!(
        app.state
            .messages()
            .page(general.id, HistoryQuery::default())
            .await
            .unwrap()
            .len(),
        0
    );

    // 1. Quiet ask: priority 4, low-stakes "do" -> zero push.
    let quiet_task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Review Toronto note".to_owned(),
                owner: Some(Owner::Person),
                priority: Some(4),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let (quiet_issue, _) = app
        .state
        .tasks()
        .ask_with_id(
            quiet_task.id,
            AskInput {
                question: "Check the Toronto note whenever you have a moment.".to_owned(),
                kind: Some("do".to_owned()),
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    assert_eq!(
        quiet_issue.decision.as_ref().unwrap().urgency,
        Some(UrgencyTier::Quiet)
    );
    assert!(apns.sent().is_empty(), "quiet ask must emit zero pushes");

    // 2. Soon ask: "choose" blocking active assistant work -> 1 quiet push (Passive + Silent).
    let soon_task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Signup card theme".to_owned(),
                owner: Some(Owner::Assistant),
                priority: Some(3),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let (soon_issue, _) = app
        .state
        .tasks()
        .ask_with_id(
            soon_task.id,
            AskInput {
                question: "Warm Morning or Crisp Paper?".to_owned(),
                kind: Some("choose".to_owned()),
                options: vec![
                    OptionIn::Plain("Warm Morning".to_owned()),
                    OptionIn::Plain("Crisp Paper".to_owned()),
                ],
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    assert_eq!(
        soon_issue.decision.as_ref().unwrap().urgency,
        Some(UrgencyTier::Soon)
    );
    let after_soon = apns.sent();
    assert_eq!(after_soon.len(), 1);
    assert_eq!(after_soon[0].1.priority(), NotificationPriority::Passive);
    assert_eq!(after_soon[0].1.sound(), NotificationSound::Silent);
    assert_eq!(after_soon[0].1.title(), "Assistant needs a choice · 1 tap");

    // 3. Now ask: priority 1 urgent approval -> 1 urgent push (TimeSensitive + Default).
    let now_task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Deploy billing fix".to_owned(),
                owner: Some(Owner::Assistant),
                priority: Some(1),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let (now_issue, _) = app
        .state
        .tasks()
        .ask_with_id(
            now_task.id,
            AskInput {
                question: "Approve billing hotfix deploy?".to_owned(),
                kind: Some("approve".to_owned()),
                options: vec![
                    OptionIn::Plain("Approve".to_owned()),
                    OptionIn::Plain("Hold".to_owned()),
                ],
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    assert_eq!(
        now_issue.decision.as_ref().unwrap().urgency,
        Some(UrgencyTier::Now)
    );
    let after_now = apns.sent();
    assert_eq!(after_now.len(), 2);
    assert_eq!(
        after_now[1].1.priority(),
        NotificationPriority::TimeSensitive
    );
    assert_eq!(after_now[1].1.sound(), NotificationSound::Default);

    // First digest tick posts 1 rollup card to #general with Now pinned first.
    let first = digest.tick().await.unwrap();
    assert_eq!(first.nudges_sent, 0);
    assert!(first.digest_posted);
    let history = app
        .call(
            Call::get(paths::HISTORY)
                .token(&session)
                .query(&format!("room={}", general.id.get())),
        )
        .await;
    assert_eq!(history.status, 200);
    let page: opensecond_api::chat::ChatPage = history.read_as();
    assert_eq!(page.chat.len(), 1);
    let block = &page.chat[0].blocks[0];
    match block {
        MessageBlock::NeedsYouDigest(card) => {
            assert_eq!(card.items.len(), 3);
            assert_eq!(card.items[0].urgency, UrgencyTier::Now);
            assert_eq!(card.items[1].urgency, UrgencyTier::Soon);
            assert_eq!(card.items[2].urgency, UrgencyTier::Quiet);
        }
        other => panic!("expected NeedsYouDigest block, got {other:?}"),
    }

    // Advance 35 minutes: exactly 1 nudge for the Now item, NO second digest within 1h.
    app.clock.advance(SignedDuration::from_mins(35));
    let at_35m = digest.tick().await.unwrap();
    assert_eq!(at_35m.nudges_sent, 1);
    assert!(!at_35m.digest_posted);
    assert_eq!(apns.sent().len(), 3);
    assert_eq!(
        apns.sent()[2].1.priority(),
        NotificationPriority::TimeSensitive
    );
    assert_eq!(
        apns.sent()[2].1.title(),
        "Assistant needs an approval · 1 tap"
    );

    // Advance another 55 minutes (90m total): 0 extra nudges, 1 hourly digest posted.
    app.clock.advance(SignedDuration::from_mins(55));
    let at_90m = digest.tick().await.unwrap();
    assert_eq!(at_90m.nudges_sent, 0, "Now item nudges at most once");
    assert!(at_90m.digest_posted, "second hourly digest after >= 1h");
    assert_eq!(apns.sent().len(), 3);
    assert_eq!(
        app.state
            .messages()
            .page(general.id, HistoryQuery::default())
            .await
            .unwrap()
            .len(),
        2
    );

    // Resolve all items and advance 2h: zero digest posted when empty.
    for tid in [quiet_task.id, soon_task.id, now_task.id] {
        app.state
            .tasks()
            .update(tid, TaskChange::status(Status::Done), Who::Person, None)
            .await
            .unwrap();
    }
    app.clock.advance(SignedDuration::from_hours(2));
    let after_done = digest.tick().await.unwrap();
    assert_eq!(after_done.nudges_sent, 0);
    assert!(!after_done.digest_posted);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies 50-item digest capping, header count, overflow summary, and ordering"
)]
async fn caps_fifty_waiting_items_at_five_with_overflow_line() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let general = app
        .state
        .rooms()
        .store()
        .create("general", app.clock.now())
        .await
        .unwrap();
    let digest = NeedsYouDigestService::from_state(&app.state);
    let today = app
        .clock
        .now()
        .to_zoned_datetime(app.state.tasks().zone().clone())
        .date();

    let mut task_ids = Vec::with_capacity(50);
    for idx in 1..=50_usize {
        app.clock.advance(SignedDuration::from_mins(1));
        let (owner, priority, kind, hard, due) = match idx {
            1 => (Owner::Assistant, 1, "approve", false, None),
            2 => (
                Owner::Assistant,
                1,
                "approve",
                true,
                Some(today.tomorrow().unwrap().tomorrow().unwrap()),
            ),
            3 => (
                Owner::Assistant,
                1,
                "approve",
                true,
                Some(today.tomorrow().unwrap()),
            ),
            4..=20 => (Owner::Assistant, 3, "choose", false, None),
            _ => (Owner::Person, 4, "do", false, None),
        };
        let task = app
            .state
            .tasks()
            .create(
                NewTask {
                    title: format!("Digest item {idx}"),
                    owner: Some(owner),
                    priority: Some(priority),
                    hard,
                    due,
                    ..NewTask::default()
                },
                Who::Assistant,
            )
            .await
            .unwrap();
        let options = if kind == "do" {
            Vec::new()
        } else {
            vec![
                OptionIn::Plain("Yes".to_owned()),
                OptionIn::Plain("No".to_owned()),
            ]
        };
        app.state
            .tasks()
            .ask_with_id(
                task.id,
                AskInput {
                    action: Some(format!("Review item {idx}")),
                    question: format!("Decide item {idx}?"),
                    kind: Some(kind.to_owned()),
                    options,
                    ..AskInput::default()
                },
                Who::Assistant,
            )
            .await
            .unwrap();
        task_ids.push(task.id);
    }

    let report = digest.tick().await.unwrap();
    assert!(report.digest_posted);
    let history = app
        .call(
            Call::get(paths::HISTORY)
                .token(&session)
                .query(&format!("room={}", general.id.get())),
        )
        .await;
    assert_eq!(history.status, 200);
    let page: opensecond_api::chat::ChatPage = history.read_as();
    assert_eq!(page.chat.len(), 1);
    assert_eq!(
        page.chat[0].text.lines().last(),
        Some("+45 more in Needs you")
    );
    match &page.chat[0].blocks[0] {
        MessageBlock::NeedsYouDigest(card) => {
            assert_eq!(card.title, "50 items waiting for you · 1h digest");
            assert_eq!(card.items.len(), 5);
            let expected = vec![
                format!("task:{}", task_ids[2].get()),
                format!("task:{}", task_ids[1].get()),
                format!("task:{}", task_ids[0].get()),
                format!("task:{}", task_ids[19].get()),
                format!("task:{}", task_ids[18].get()),
            ];
            let actual: Vec<&str> = card.items.iter().map(|i| i.key.as_str()).collect();
            assert_eq!(actual, expected);
        }
        other => panic!("expected NeedsYouDigest block, got {other:?}"),
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "tests live start-deadline sweep routing and legacy Waiting escalation suppression"
)]
async fn start_deadline_routes_to_main_and_legacy_start_failure_asks_never_surface() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        ..deps
    })
    .await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let general = app
        .state
        .rooms()
        .store()
        .create("general", app.clock.now())
        .await
        .unwrap();
    let digest = NeedsYouDigestService::from_state(&app.state);

    let scheduled = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Job waiting for runner".to_owned(),
                body: Some("Run operational check.".to_owned()),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.clock.advance(SignedDuration::from_mins(3));
    assert_eq!(app.state.tasks().sweep_start_deadlines().await.unwrap(), 1);
    assert!(
        db.events()
            .exists(&format!("start_deadline_main:{}", scheduled.id.get()))
            .await
            .unwrap()
    );
    assert_eq!(app.state.tasks().sweep_start_deadlines().await.unwrap(), 0);
    assert!(
        !db.events()
            .exists(&format!("start_deadline_needs_you:{}", scheduled.id.get()))
            .await
            .unwrap()
    );
    assert_ne!(
        app.state.tasks().status_of(scheduled.id).await.unwrap(),
        Some(Status::Waiting)
    );

    // Simulate a pre-existing legacy escalation row already stored as Waiting in SQLite.
    let legacy = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Legacy stalled task".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .ask_with_id(
            legacy.id,
            AskInput {
                action: Some(format!("Fix start failure on {}", legacy.key())),
                question: "Task failed to start on any runner within 2 minutes.".to_owned(),
                context: Some("Escalated automatically after failing to start.".to_owned()),
                options: vec![
                    OptionIn::Plain("Retry now".to_owned()),
                    OptionIn::Plain("Cancel task".to_owned()),
                ],
                kind: Some("do".to_owned()),
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();

    // Non-destructive: history remains intact, yet never surfaces to the owner.
    let history_lines = db.tasks().history(legacy.id).await.unwrap();
    assert_ne!(history_lines.len(), 0);

    let report = digest.tick().await.unwrap();
    assert_eq!(report.nudges_sent, 0);
    assert!(!report.digest_posted);
    assert_eq!(
        app.state
            .messages()
            .page(general.id, HistoryQuery::default())
            .await
            .unwrap()
            .len(),
        0
    );

    let state: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let needs = state.needs.as_ref().unwrap();
    assert_eq!((needs.tasks, needs.approvals, needs.total), (0, 0, 0));
    assert!(
        !state
            .working
            .iter()
            .any(
                |row| row.task.map(opensecond_api::ids::TaskId::get) == Some(legacy.id.get())
                    && row.state == WorkState::Waiting
            )
    );
    let legacy_issue = state
        .issues
        .iter()
        .find(|i| i.id.get() == legacy.id.get())
        .unwrap();
    assert_ne!(legacy_issue.section, Some(TaskState::NeedsYou));
    assert_ne!(
        legacy_issue.live.as_ref().and_then(|l| l.surface.clone()),
        Some(AttentionSurface::NeedsYou)
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "advances clock through 15d and 53d checks including imminent hard deadline exception"
)]
async fn stale_asks_over_14_days_downgrade_to_quiet_and_skip_nudges() {
    let (apns, _fcm, senders) = FakePush::pair();
    let app = TestApp::with_push(AuthMode::Enforce, senders).await;
    let session = app.sign_in().await;
    app.call(
        Call::post(paths::DEVICES)
            .token(&session)
            .json(&json!({ "token": iphone('d'), "env": "production" })),
    )
    .await;
    let general = app
        .state
        .rooms()
        .store()
        .create("general", app.clock.now())
        .await
        .unwrap();
    let digest = NeedsYouDigestService::from_state(&app.state);

    let soon_task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Stale design choice".to_owned(),
                owner: Some(Owner::Assistant),
                priority: Some(3),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .ask_with_id(
            soon_task.id,
            AskInput {
                question: "Pick header spacing?".to_owned(),
                kind: Some("choose".to_owned()),
                options: vec![
                    OptionIn::Plain("Tight".to_owned()),
                    OptionIn::Plain("Airy".to_owned()),
                ],
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();

    let now_task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Stale approval".to_owned(),
                owner: Some(Owner::Assistant),
                priority: Some(1),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .ask_with_id(
            now_task.id,
            AskInput {
                question: "Approve legacy patch?".to_owned(),
                kind: Some("approve".to_owned()),
                options: vec![
                    OptionIn::Plain("Approve".to_owned()),
                    OptionIn::Plain("Hold".to_owned()),
                ],
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();

    let hard_due = (app.clock.now() + SignedDuration::from_hours(16 * 24))
        .to_zoned_datetime(app.state.tasks().zone().clone())
        .date();
    let imminent_task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Live hard deadline".to_owned(),
                owner: Some(Owner::Assistant),
                priority: Some(1),
                hard: true,
                due: Some(hard_due),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .ask_with_id(
            imminent_task.id,
            AskInput {
                question: "Approve filing before deadline?".to_owned(),
                kind: Some("approve".to_owned()),
                options: vec![
                    OptionIn::Plain("Approve".to_owned()),
                    OptionIn::Plain("Hold".to_owned()),
                ],
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let pushes_before = apns.sent().len();

    // Advance 15 days: stale tasks downgrade to Quiet, imminent hard deadline stays Now.
    app.clock.advance(SignedDuration::from_hours(15 * 24));
    let session = app.sign_in().await;
    let state_15d: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    for tid in [soon_task.id, now_task.id] {
        let issue = state_15d
            .issues
            .iter()
            .find(|i| i.id.get() == tid.get())
            .unwrap();
        assert_eq!(
            issue.decision.as_ref().unwrap().urgency,
            Some(UrgencyTier::Quiet)
        );
        let row = state_15d
            .working
            .iter()
            .find(|r| r.task.map(opensecond_api::ids::TaskId::get) == Some(tid.get()))
            .unwrap();
        assert_eq!(
            row.waiting.as_ref().unwrap().urgency,
            Some(UrgencyTier::Quiet)
        );
    }
    let imminent_issue = state_15d
        .issues
        .iter()
        .find(|i| i.id.get() == imminent_task.id.get())
        .unwrap();
    assert_eq!(
        imminent_issue.decision.as_ref().unwrap().urgency,
        Some(UrgencyTier::Now)
    );

    let report_15d = digest.tick().await.unwrap();
    assert_eq!(
        report_15d.nudges_sent, 1,
        "only live imminent hard deadline nudges"
    );
    assert!(report_15d.digest_posted);
    assert_eq!(apns.sent().len(), pushes_before + 1);
    let page_15d: opensecond_api::chat::ChatPage = app
        .call(
            Call::get(paths::HISTORY)
                .token(&session)
                .query(&format!("room={}", general.id.get())),
        )
        .await
        .read_as();
    match &page_15d.chat[0].blocks[0] {
        MessageBlock::NeedsYouDigest(card) => {
            assert_eq!(card.items.len(), 3);
            assert_eq!(
                card.items[0].key,
                format!("task:{}", imminent_task.id.get())
            );
            assert_eq!(card.items[0].urgency, UrgencyTier::Now);
            assert_eq!(card.items[1].urgency, UrgencyTier::Quiet);
            assert_eq!(card.items[2].urgency, UrgencyTier::Quiet);
        }
        other => panic!("expected NeedsYouDigest block, got {other:?}"),
    }

    // Advance to 53 days total: even the formerly imminent hard deadline is now past & Quiet.
    app.clock.advance(SignedDuration::from_hours(38 * 24));
    let session = app.sign_in().await;
    let state_53d: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    for tid in [soon_task.id, now_task.id, imminent_task.id] {
        let issue = state_53d
            .issues
            .iter()
            .find(|i| i.id.get() == tid.get())
            .unwrap();
        assert_eq!(
            issue.decision.as_ref().unwrap().urgency,
            Some(UrgencyTier::Quiet)
        );
    }
    let report_53d = digest.tick().await.unwrap();
    assert_eq!(report_53d.nudges_sent, 0);
    assert!(report_53d.digest_posted);
    let page_53d: opensecond_api::chat::ChatPage = app
        .call(
            Call::get(paths::HISTORY)
                .token(&session)
                .query(&format!("room={}", general.id.get())),
        )
        .await
        .read_as();
    let newest = page_53d.chat.last().unwrap();
    match &newest.blocks[0] {
        MessageBlock::NeedsYouDigest(card) => {
            assert_eq!(card.items.len(), 3);
            assert!(card.items.iter().all(|i| i.urgency == UrgencyTier::Quiet));
        }
        other => panic!("expected NeedsYouDigest block, got {other:?}"),
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "tests deduplication of duplicate tasks, proxies, approvals, and closed tasks"
)]
async fn deduplicates_repeated_asks_and_excludes_closed_or_resolved_items() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let general = app
        .state
        .rooms()
        .store()
        .create("general", app.clock.now())
        .await
        .unwrap();
    let made = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "ops-helper",
            "name": "Ops helper",
            "principal": "Owner",
        })))
        .await;
    assert_eq!(made.status, 200, "{}", made.text);
    let agent = AgentId::parse("ops-helper").unwrap();
    let digest = NeedsYouDigestService::from_state(&app.state);

    // 1. Two tasks with identical normalized action collapse into one.
    let dup_a = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Banner A".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .ask_with_id(
            dup_a.id,
            AskInput {
                action: Some("Approve launch banner".to_owned()),
                question: "Ship launch banner?".to_owned(),
                kind: Some("choose".to_owned()),
                options: vec![
                    OptionIn::Plain("Ship".to_owned()),
                    OptionIn::Plain("Hold".to_owned()),
                ],
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let dup_b = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Banner B".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .ask_with_id(
            dup_b.id,
            AskInput {
                action: Some("  approve launch banner! ".to_owned()),
                question: "Ship launch banner?".to_owned(),
                kind: Some("choose".to_owned()),
                options: vec![
                    OptionIn::Plain("Ship".to_owned()),
                    OptionIn::Plain("Hold".to_owned()),
                ],
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();

    // 2. Open proxy task collapses into its target; proxy to a Done task is excluded.
    let target_open = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Open target".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .ask_with_id(
            target_open.id,
            AskInput {
                action: Some("Pick DNS provider".to_owned()),
                question: "Which DNS provider?".to_owned(),
                kind: Some("choose".to_owned()),
                options: vec![
                    OptionIn::Plain("Cloudflare".to_owned()),
                    OptionIn::Plain("Route53".to_owned()),
                ],
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let proxy_open = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Proxy open".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .update(
            proxy_open.id,
            TaskChange {
                status: Some(Status::Waiting),
                action: Some(Some(format!("One yes on {}, then go", target_open.key()))),
                ..TaskChange::default()
            },
            Who::Assistant,
            None,
        )
        .await
        .unwrap();

    let target_done = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Done target".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .update(
            target_done.id,
            TaskChange::status(Status::Done),
            Who::Person,
            None,
        )
        .await
        .unwrap();
    let proxy_done = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Proxy done".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .update(
            proxy_done.id,
            TaskChange {
                status: Some(Status::Waiting),
                action: Some(Some(format!("One yes on {}, then go", target_done.key()))),
                ..TaskChange::default()
            },
            Who::Assistant,
            None,
        )
        .await
        .unwrap();

    // 3. Task with pending owner approval collapses to the approval; approval on Done task is excluded.
    let task_with_approval = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Deploy api".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .ask_with_id(
            task_with_approval.id,
            AskInput {
                action: Some("Confirm deploy".to_owned()),
                question: "Deploy now?".to_owned(),
                kind: Some("approve".to_owned()),
                options: vec![
                    OptionIn::Plain("Yes".to_owned()),
                    OptionIn::Plain("No".to_owned()),
                ],
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let approval_open = match app
        .state
        .approvals()
        .request(
            &agent,
            &StepAsk {
                kind: ActionKind::Deploy,
                target: "prod".to_owned(),
                summary: "Deploy API release".to_owned(),
                text: None,
                files: Vec::new(),
                amount_cents: None,
                task: Some(task_with_approval.id),
                in_guest_room: false,
            },
        )
        .await
        .unwrap()
    {
        Asked::Waiting(req) => req.request.id,
        other => panic!("expected waiting approval, got {other:?}"),
    };

    let done_task_with_approval = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Already shipped".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .update(
            done_task_with_approval.id,
            TaskChange::status(Status::Done),
            Who::Person,
            None,
        )
        .await
        .unwrap();
    match app
        .state
        .approvals()
        .request(
            &agent,
            &StepAsk {
                kind: ActionKind::Deploy,
                target: "prod".to_owned(),
                summary: "Stale deploy for done task".to_owned(),
                text: None,
                files: Vec::new(),
                amount_cents: None,
                task: Some(done_task_with_approval.id),
                in_guest_room: false,
            },
        )
        .await
        .unwrap()
    {
        Asked::Waiting(_) => {}
        other => panic!("expected waiting approval, got {other:?}"),
    }

    let report = digest.tick().await.unwrap();
    assert!(report.digest_posted);
    let page: opensecond_api::chat::ChatPage = app
        .call(
            Call::get(paths::HISTORY)
                .token(&session)
                .query(&format!("room={}", general.id.get())),
        )
        .await
        .read_as();
    match &page.chat[0].blocks[0] {
        MessageBlock::NeedsYouDigest(card) => {
            assert_eq!(card.title, "3 items waiting for you · 1h digest");
            assert_eq!(card.items.len(), 3);
            let keys: Vec<&str> = card.items.iter().map(|i| i.key.as_str()).collect();
            assert!(keys.contains(&format!("approval:{}", approval_open.get()).as_str()));
            assert!(keys.contains(&format!("task:{}", target_open.id.get()).as_str()));
            assert!(!keys.contains(&format!("task:{}", proxy_open.id.get()).as_str()));
            assert!(!keys.contains(&format!("task:{}", proxy_done.id.get()).as_str()));
            assert!(!keys.contains(&format!("task:{}", task_with_approval.id.get()).as_str()));
            assert_eq!(
                keys.iter()
                    .filter(|k| **k == format!("task:{}", dup_a.id.get())
                        || **k == format!("task:{}", dup_b.id.get()))
                    .count(),
                1
            );
        }
        other => panic!("expected NeedsYouDigest block, got {other:?}"),
    }

    let state: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let needs = state.needs.as_ref().unwrap();
    assert_eq!((needs.approvals, needs.tasks, needs.total), (1, 2, 3));
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies baseline cutoff, closed-task guards, and explicit post-cutoff dispatch"
)]
async fn sweeper_cutoff_skips_preexisting_tasks_and_finished_tasks_never_surface() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        ..deps
    })
    .await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let general = app
        .state
        .rooms()
        .store()
        .create("general", app.clock.now())
        .await
        .unwrap();
    let digest = NeedsYouDigestService::from_state(&app.state);

    // 1. Pre-existing task created before the sweeper baseline must not trigger retroactively.
    let preexisting = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Pre-existing queued job".to_owned(),
                body: Some("Created before cutoff.".to_owned()),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.clock.advance(SignedDuration::from_mins(10));
    let cutoff = app.clock.now();
    db.settings()
        .set(
            &opensecond_server::services::tasks::START_DEADLINE_BASELINE_KEY,
            &cutoff.to_string(),
        )
        .await
        .unwrap();
    app.clock.advance(SignedDuration::from_mins(5));
    assert_eq!(app.state.tasks().sweep_start_deadlines().await.unwrap(), 0);
    assert!(
        !db.events()
            .exists(&format!("start_deadline_main:{}", preexisting.id.get()))
            .await
            .unwrap()
    );

    // 2. Closed tasks created after baseline never trigger start-deadline/stall events or Needs You.
    let done_task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Finished job".to_owned(),
                body: Some("Already done.".to_owned()),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .ask_with_id(
            done_task.id,
            AskInput {
                question: "Old question before completion?".to_owned(),
                kind: Some("choose".to_owned()),
                options: vec![
                    OptionIn::Plain("Yes".to_owned()),
                    OptionIn::Plain("No".to_owned()),
                ],
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .update(
            done_task.id,
            TaskChange::status(Status::Done),
            Who::Person,
            None,
        )
        .await
        .unwrap();

    let canceled_task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Canceled job".to_owned(),
                body: Some("No longer needed.".to_owned()),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .update(
            canceled_task.id,
            TaskChange::status(Status::Canceled),
            Who::Person,
            None,
        )
        .await
        .unwrap();

    app.clock.advance(SignedDuration::from_mins(5));
    assert_eq!(app.state.tasks().sweep_start_deadlines().await.unwrap(), 0);
    assert_eq!(app.state.tasks().wake_stalled().await.unwrap(), 0);
    for tid in [done_task.id, canceled_task.id] {
        assert!(
            !db.events()
                .exists(&format!("start_deadline_main:{}", tid.get()))
                .await
                .unwrap()
        );
    }
    let report = digest.tick().await.unwrap();
    assert!(!report.digest_posted);
    assert_eq!(
        app.state
            .messages()
            .page(general.id, HistoryQuery::default())
            .await
            .unwrap()
            .len(),
        0
    );
    let state: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    // Only the open pre-existing task's PlacementFailed diagnostic remains; neither closed task counts.
    assert_eq!(state.needs.as_ref().map(|n| n.total), Some(1));
    assert_eq!(state.needs.as_ref().map(|n| n.tasks), Some(1));
    assert!(state.issues.iter().any(|i| {
        i.id.get() == preexisting.id.get()
            && i.live
                .as_ref()
                .and_then(|l| l.idle.as_ref())
                .is_some_and(|idle| {
                    idle.code == opensecond_api::task_live::IdleCode::PlacementFailed
                })
    }));
    assert!(!state.working.iter().any(|row| {
        matches!(
            row.task.map(opensecond_api::ids::TaskId::get),
            Some(id) if id == done_task.id.get() || id == canceled_task.id.get()
        )
    }));
    for tid in [done_task.id, canceled_task.id] {
        assert!(
            !state
                .issues
                .iter()
                .any(|i| i.id.get() == tid.get() && i.section == Some(TaskState::NeedsYou))
        );
    }

    // 3. Explicit active dispatch after cutoff makes the pre-existing task eligible, routing only to Main.
    let _outcome = app.state.tasks().workers().kickoff(preexisting.id).await;
    assert_eq!(app.state.tasks().sweep_start_deadlines().await.unwrap(), 1);
    assert!(
        db.events()
            .exists(&format!("start_deadline_main:{}", preexisting.id.get()))
            .await
            .unwrap()
    );
    assert_ne!(
        app.state.tasks().status_of(preexisting.id).await.unwrap(),
        Some(Status::Waiting)
    );
    let report_after_dispatch = digest.tick().await.unwrap();
    assert!(!report_after_dispatch.digest_posted);
}
