//! Integration tests for Needs You 3-tier urgency push routing, single 30-minute `Now` nudges,
//! and the rate-limited 1-hour `#general` digest rollup card.

use jiff::SignedDuration;
use opensecond_api::chat::MessageBlock;
use opensecond_api::needs_you::UrgencyTier;
use opensecond_api::paths;
use opensecond_core::Clock as _;
use opensecond_core::message::HistoryQuery;
use opensecond_core::room_notifications::{NotificationPriority, NotificationSound};
use opensecond_core::task::{Owner, Status, TaskChange, Who};
use opensecond_db::NewTask;
use opensecond_server::config::AuthMode;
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
                    opensecond_core::task::ask::OptionIn::Plain("Warm Morning".to_owned()),
                    opensecond_core::task::ask::OptionIn::Plain("Crisp Paper".to_owned()),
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
                    opensecond_core::task::ask::OptionIn::Plain("Approve".to_owned()),
                    opensecond_core::task::ask::OptionIn::Plain("Hold".to_owned()),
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
