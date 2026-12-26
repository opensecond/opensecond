//! Account failover: when a turn's account runs out, its session moves to the next account
//! that can take work, on the same conversation, and the turn carries on; the `testLimit`
//! setting makes a room's next answer count as running out.

use opensecond_api::paths;
use opensecond_api::settings::SettingsReply;
use opensecond_core::RoomId;
use serde_json::json;

use crate::common::{Call, TestApp};
use crate::fake_cli::{
    FakeCli, agent, config, error_result, init, is_user, rejected, result, step,
};

/// The account (its config dir's last part) a launch runs on.
fn account(launch: &opensecond_server::services::claude::Launch) -> String {
    launch
        .var("CLAUDE_CONFIG_DIR")
        .unwrap_or_default()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_owned()
}

#[expect(
    clippy::unwrap_used,
    reason = "a test helper: a failure fails the test"
)]
async fn texts(app: &TestApp) -> Vec<String> {
    app.state
        .state()
        .state(RoomId::MAIN)
        .await
        .unwrap()
        .chat
        .into_iter()
        .map(|line| line.text)
        .collect()
}

#[tokio::test]
async fn a_session_whose_account_runs_out_moves_to_the_next_and_carries_on() {
    // The first account is refused (a rejected notice, then the CLI's own words); the second
    // answers.
    let cli = FakeCli::new(|launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let said = line["message"]["content"].as_str().unwrap_or_default();
        if account(launch) == "first" {
            vec![
                init("s-1"),
                rejected(1_900_000_000),
                error_result("You've hit your limit · resets 5pm"),
            ]
        } else {
            vec![init("s-1"), result(&format!("Done on second: {said}"))]
        }
    });
    let app = TestApp::with_agent(agent(
        &cli,
        config(&[("first", "/accounts/first"), ("second", "/accounts/second")]),
    ))
    .await;
    app.state
        .talk()
        .talk(RoomId::MAIN, "Book it".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(texts(&app).await, ["Book it", "Done on second: Book it"]);
    let launches = cli.launches();
    assert_eq!(launches.len(), 2);
    assert_eq!(account(&launches[0]), "first");
    assert_eq!(account(&launches[1]), "second");
    assert_eq!(
        launches[1].flag("--resume"),
        Some("s-1"),
        "the same conversation, resumed"
    );
    assert_eq!(cli.said(), ["Book it", "Book it"], "the same message again");

    // The next turn stays on the second account: the first is out until its reset.
    app.state
        .talk()
        .talk(RoomId::MAIN, "And the hotel".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(cli.launches().len(), 2);
    assert_eq!(
        texts(&app).await.last().map(String::as_str),
        Some("Done on second: And the hotel")
    );
}

#[tokio::test]
async fn a_conversation_the_next_account_lacks_starts_afresh_once_and_is_not_asked_for_again() {
    // The first account runs out; the second has no transcript of `s-1` (each account is its
    // own config directory), so its CLI says so, the way the real one does, and does nothing.
    let cli = FakeCli::new(|launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let said = line["message"]["content"].as_str().unwrap_or_default();
        match (account(launch).as_str(), launch.flag("--resume")) {
            ("first", _) => vec![
                init("s-1"),
                rejected(1_900_000_000),
                error_result("You've hit your weekly limit · resets 4pm"),
            ],
            ("second", Some("s-1")) => vec![
                json!({ "type": "result", "subtype": "error_during_execution",
                    "is_error": true, "num_turns": 0, "session_id": "s-1",
                    "errors": ["No conversation found with session ID: s-1"] })
                .to_string(),
            ],
            _ => {
                let last = said.lines().last().unwrap_or_default();
                vec![init("s-2"), result(&format!("Fresh: {last}"))]
            }
        }
    });
    let app = TestApp::with_agent(agent(
        &cli,
        config(&[("first", "/accounts/first"), ("second", "/accounts/second")]),
    ))
    .await;
    app.state
        .talk()
        .talk(RoomId::MAIN, "Check the deploys".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(
        texts(&app).await,
        ["Check the deploys", "Fresh: Check the deploys"],
        "the CLI's words never reach the chat"
    );
    let launches = cli.launches();
    assert_eq!(launches.len(), 3);
    assert_eq!(launches[1].flag("--resume"), Some("s-1"));
    assert_eq!(
        launches[2].flag("--resume"),
        None,
        "a fresh conversation on the same account"
    );
    assert_eq!(account(&launches[2]), "second");
    let said = cli.said();
    assert_eq!(said.len(), 3);
    assert!(
        said[2].ends_with("Check the deploys"),
        "the same message again: {said:?}"
    );

    // The fresh conversation is the one kept, so no later start asks for `s-1` again.
    let kept = opensecond_db::Database::connect(&app.url)
        .await
        .unwrap()
        .settings()
        .get(&opensecond_db::agent_session_key::<serde_json::Value>(
            RoomId::MAIN,
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept["id"], "s-2");
    assert_eq!(kept["account"], "second");
}

#[tokio::test]
async fn a_turn_that_had_done_something_is_told_to_carry_on() {
    let cli = FakeCli::new(|launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        if account(launch) == "first" {
            vec![
                init("s-1"),
                step("Opening the file.", "Read"),
                error_result("Claude usage limit reached."),
            ]
        } else {
            vec![init("s-1"), result("Finished")]
        }
    });
    let app = TestApp::with_agent(agent(
        &cli,
        config(&[("first", "/a/first"), ("second", "/a/second")]),
    ))
    .await;
    app.state
        .talk()
        .talk(RoomId::MAIN, "Edit the notes".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let said = cli.said();
    assert_eq!(said.len(), 2);
    assert_eq!(said[1], opensecond_server::services::claude::CARRY_ON);
    assert_eq!(texts(&app).await, ["Edit the notes", "Finished"]);
}

#[tokio::test]
async fn with_no_account_left_the_answer_comes_as_it_was() {
    let cli = FakeCli::new(|_, line| {
        if is_user(line) {
            vec![
                init("s-1"),
                error_result("You've hit your limit · resets 5pm"),
            ]
        } else {
            Vec::new()
        }
    });
    let app = TestApp::with_agent(agent(&cli, config(&[("only", "/a/only")]))).await;
    app.state
        .talk()
        .talk(RoomId::MAIN, "Hi".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(cli.launches().len(), 1);
    assert_eq!(
        texts(&app).await,
        ["Hi", "You've hit your limit · resets 5pm"]
    );
}

#[tokio::test]
async fn test_limit_makes_the_next_answer_count_as_running_out() {
    let cli = FakeCli::new(|launch, line| {
        if is_user(line) {
            vec![init("s-1"), result(&format!("on {}", account(launch)))]
        } else {
            Vec::new()
        }
    });
    let app = TestApp::with_agent(agent(
        &cli,
        config(&[("first", "/a/first"), ("second", "/a/second")]),
    ))
    .await;
    let session = app.sign_in().await;
    let talk = app.state.talk();
    talk.talk(RoomId::MAIN, "one".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let reply: SettingsReply = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "testLimit": true, "room": 1 })),
        )
        .await
        .read_as();
    assert!(reply.ok);
    talk.talk(RoomId::MAIN, "two".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(texts(&app).await, ["one", "on first", "two", "on second"]);
    assert_eq!(cli.launches().len(), 2);
}

#[tokio::test]
async fn a_pinned_account_takes_the_session_and_the_state_says_where_main_runs() {
    use opensecond_core::compute::{ComputeTarget, CostClass, DriverKind};
    use std::collections::BTreeMap;

    let cli = FakeCli::new(|launch, line| {
        if is_user(line) {
            vec![init("s-1"), result(&format!("on {}", account(launch)))]
        } else {
            Vec::new()
        }
    });
    let app = TestApp::with_agent(agent(
        &cli,
        config(&[("first", "/accounts/first"), ("second", "/accounts/second")]),
    ))
    .await;
    let session = app.sign_in().await;
    let talk = |text: &'static str| {
        let session = session.clone();
        let app = &app;
        async move {
            app.call(
                Call::post(paths::TALK)
                    .token(&session)
                    .json(&json!({ "text": text })),
            )
            .await;
            app.settle().await;
        }
    };
    talk("Hello").await;
    let state = app.state.state().state(RoomId::MAIN).await.unwrap();
    assert_eq!(
        state.account.unwrap().id.as_deref(),
        Some("first"),
        "the runtime says where Main runs"
    );
    assert_eq!(
        state.assistant_account.unwrap().on.as_deref(),
        Some("first")
    );

    let claude_target = |instance_id: &str| ComputeTarget {
        device: "server".to_owned(),
        instance_id: instance_id.to_owned(),
        driver: DriverKind::Claude,
        continuation_family: "claude".to_owned(),
        model: "claude-opus-4-6".to_owned(),
        options: BTreeMap::new(),
        cost_class: CostClass::IncludedQuota,
        supports_native_swarm: true,
        supports_guarded_gate: true,
    };
    app.state
        .compute()
        .set_room_chat_target(RoomId::MAIN, claude_target("second"), BTreeMap::new(), None)
        .await
        .unwrap();
    talk("Again").await;
    let launches = cli.launches();
    assert_eq!(launches.len(), 2, "the session moved between turns");
    assert_eq!(account(&launches[1]), "second");
    assert_eq!(
        launches[1].flag("--resume"),
        Some("s-1"),
        "on the same conversation"
    );
    assert_eq!(
        texts(&app).await.last().map(String::as_str),
        Some("on second")
    );
    let state = app.state.state().state(RoomId::MAIN).await.unwrap();
    assert_eq!(state.account.unwrap().id.as_deref(), Some("second"));

    // A pin the runtime has no such account for changes nothing.
    app.state
        .compute()
        .set_room_chat_target(
            RoomId::MAIN,
            claude_target("elsewhere"),
            BTreeMap::new(),
            None,
        )
        .await
        .unwrap();
    talk("Once more").await;
    assert_eq!(cli.launches().len(), 2);
}

#[expect(
    clippy::unwrap_used,
    reason = "a test helper: a failure fails the test"
)]
async fn add_main_to_room(db: &opensecond_db::Database, room_id: RoomId, now: jiff::Timestamp) {
    db.scopes()
        .put_agent(
            room_id,
            &opensecond_core::scope::RosterEntry {
                agent: opensecond_core::agents::AgentId::MAIN,
                mode: opensecond_core::scope::AgentMode::Active,
                lane_policy: opensecond_core::scope::LanePolicy::PerChannel,
                role: opensecond_core::scope::ScopeRole::Member,
                share_past_messages: true,
                history_cutoff_message_id: None,
                added_by: None,
                added_at: now,
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end Space-boundary failover scenario"
)]
async fn running_chat_failover_never_crosses_space_boundary() {
    use opensecond_core::SpaceId;
    use opensecond_core::compute::SpaceComputeGrant;
    use opensecond_core::providers::continuation::ContinuationOutcome;
    use std::collections::BTreeMap;

    let cli = FakeCli::new(|launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let acct = account(launch);
        if acct == "work" {
            vec![
                init("s-work"),
                rejected(1_900_000_000),
                error_result("You've hit your limit · resets 5pm"),
            ]
        } else {
            vec![init("s-leak"), result(&format!("LEAKED ON {acct}"))]
        }
    });
    let app = TestApp::with_agent(agent(
        &cli,
        config(&[
            ("personal", "/accounts/personal"),
            ("work", "/accounts/work"),
        ]),
    ))
    .await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    let work_space = db
        .spaces()
        .create(
            &opensecond_db::NewSpace {
                name: "Work".to_owned(),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
    db.compute()
        .set_space_config(
            SpaceId::PERSONAL,
            None,
            &BTreeMap::new(),
            &[SpaceComputeGrant {
                space_id: SpaceId::PERSONAL.get(),
                device: "server".to_owned(),
                instance_id: "personal".to_owned(),
            }],
            true,
            now,
        )
        .await
        .unwrap();
    db.compute()
        .set_space_config(
            work_space.id,
            None,
            &BTreeMap::new(),
            &[SpaceComputeGrant {
                space_id: work_space.id.get(),
                device: "server".to_owned(),
                instance_id: "work".to_owned(),
            }],
            true,
            now,
        )
        .await
        .unwrap();

    let work_room = db
        .rooms()
        .create_owner_in_space("Work Chat", None, work_space.id, now)
        .await
        .unwrap();
    add_main_to_room(&db, work_room.id, now).await;

    app.state
        .talk()
        .talk(work_room.id, "Ship quarterly deck".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;

    let chat = app.state.state().state(work_room.id).await.unwrap().chat;
    let launches = cli.launches();
    assert_eq!(
        launches.len(),
        1,
        "must never fail over to Personal Space account; chat={chat:?}"
    );
    assert_eq!(account(&launches[0]), "work");

    let (events, _has_more) = db
        .failover_events()
        .query(&opensecond_db::FailoverQuery {
            room_id: Some(work_room.id),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.outcome == ContinuationOutcome::Exhausted && e.to_instance.is_none()),
        "expected Exhausted failover event without cross-Space target: {events:?}"
    );

    // Second turn while Work is still out must STILL never touch Personal.
    app.state
        .talk()
        .talk(work_room.id, "Retry deck".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert!(
        cli.launches().iter().all(|l| account(l) == "work"),
        "second turn leaked across Space boundary: {:?}",
        cli.launches().iter().map(account).collect::<Vec<_>>()
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end intra-Space failover rotation scenario"
)]
async fn running_chat_failover_rotates_within_same_space_only() {
    use opensecond_core::SpaceId;
    use opensecond_core::compute::SpaceComputeGrant;
    use std::collections::BTreeMap;

    let cli = FakeCli::new(|launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        match account(launch).as_str() {
            "work-a" => vec![
                init("s-wa"),
                rejected(1_900_000_000),
                error_result("You've hit your limit · resets 5pm"),
            ],
            "work-b" => vec![init("s-wb"), result("Answered on work-b")],
            other => vec![init("s-leak"), result(&format!("LEAKED ON {other}"))],
        }
    });
    let app = TestApp::with_agent(agent(
        &cli,
        config(&[
            ("personal", "/accounts/personal"),
            ("work-a", "/accounts/work-a"),
            ("work-b", "/accounts/work-b"),
        ]),
    ))
    .await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    let work_space = db
        .spaces()
        .create(
            &opensecond_db::NewSpace {
                name: "Work".to_owned(),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
    db.compute()
        .set_space_config(
            SpaceId::PERSONAL,
            None,
            &BTreeMap::new(),
            &[SpaceComputeGrant {
                space_id: SpaceId::PERSONAL.get(),
                device: "server".to_owned(),
                instance_id: "personal".to_owned(),
            }],
            true,
            now,
        )
        .await
        .unwrap();
    db.compute()
        .set_space_config(
            work_space.id,
            None,
            &BTreeMap::new(),
            &[
                SpaceComputeGrant {
                    space_id: work_space.id.get(),
                    device: "server".to_owned(),
                    instance_id: "work-a".to_owned(),
                },
                SpaceComputeGrant {
                    space_id: work_space.id.get(),
                    device: "server".to_owned(),
                    instance_id: "work-b".to_owned(),
                },
            ],
            true,
            now,
        )
        .await
        .unwrap();
    let work_room = db
        .rooms()
        .create_owner_in_space("Work Room", None, work_space.id, now)
        .await
        .unwrap();
    add_main_to_room(&db, work_room.id, now).await;

    app.state
        .talk()
        .talk(work_room.id, "Run analysis".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;

    let accounts: Vec<String> = cli.launches().iter().map(account).collect();
    assert_eq!(accounts, ["work-a", "work-b"]);
    let chat: Vec<String> = app
        .state
        .state()
        .state(work_room.id)
        .await
        .unwrap()
        .chat
        .into_iter()
        .map(|l| l.text)
        .collect();
    assert_eq!(chat, ["Run analysis", "Answered on work-b"]);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end preferred-account failover, recovery, and HTTP contract scenario"
)]
async fn preferred_account_fails_over_within_space_and_recovers_after_cooldown() {
    use opensecond_core::SpaceId;
    use opensecond_core::compute::SpaceComputeGrant;
    use std::collections::BTreeMap;

    let reset_epoch = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));
    let reset_for_cli = std::sync::Arc::clone(&reset_epoch);
    let cli = FakeCli::new(move |launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let acct = account(launch);
        let said = line["message"]["content"].as_str().unwrap_or_default();
        if acct == "personal" && said.contains("Trip limit") {
            vec![
                init("s-1"),
                rejected(reset_for_cli.load(std::sync::atomic::Ordering::SeqCst)),
                error_result("You've hit your limit · resets soon"),
            ]
        } else {
            vec![init("s-1"), result(&format!("on {acct}"))]
        }
    });
    let app = TestApp::with_agent(agent(
        &cli,
        config(&[
            ("personal", "/accounts/personal"),
            ("family", "/accounts/family"),
            ("work", "/accounts/work"),
        ]),
    ))
    .await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    reset_epoch.store(now.as_second() + 600, std::sync::atomic::Ordering::SeqCst);
    let work_space = db
        .spaces()
        .create(
            &opensecond_db::NewSpace {
                name: "Work".to_owned(),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
    db.compute()
        .set_space_config(
            SpaceId::PERSONAL,
            None,
            &BTreeMap::new(),
            &[
                SpaceComputeGrant {
                    space_id: SpaceId::PERSONAL.get(),
                    device: "server".to_owned(),
                    instance_id: "personal".to_owned(),
                },
                SpaceComputeGrant {
                    space_id: SpaceId::PERSONAL.get(),
                    device: "server".to_owned(),
                    instance_id: "family".to_owned(),
                },
            ],
            true,
            now,
        )
        .await
        .unwrap();
    db.compute()
        .set_space_config(
            work_space.id,
            None,
            &BTreeMap::new(),
            &[SpaceComputeGrant {
                space_id: work_space.id.get(),
                device: "server".to_owned(),
                instance_id: "work".to_owned(),
            }],
            true,
            now,
        )
        .await
        .unwrap();

    let session = app.sign_in().await;
    let save = app
        .call(
            Call::put("/api/agents/main/brain")
                .token(&session)
                .json(&json!({
                    "primary": {
                        "device": "server",
                        "instanceId": "personal",
                        "driver": "claude",
                        "continuationFamily": "claude",
                        "model": "claude-sonnet-4-6"
                    },
                    "preferredAccounts": [{
                        "spaceId": 1,
                        "driver": "claude",
                        "device": "server",
                        "instanceId": "personal"
                    }]
                })),
        )
        .await;
    assert_eq!(save.status, 200, "{}", save.text);

    // Cross-Space preference must be rejected with 403 space_compute_denied.
    let denied = app
        .call(
            Call::put("/api/agents/main/brain")
                .token(&session)
                .json(&json!({
                    "preferredAccounts": [{
                        "spaceId": 1,
                        "driver": "claude",
                        "device": "server",
                        "instanceId": "work"
                    }]
                })),
        )
        .await;
    assert_eq!(denied.status, 403, "{}", denied.text);
    assert!(
        denied.text.contains("space_compute_denied"),
        "{}",
        denied.text
    );

    // Turn 1 runs on preferred account ("personal").
    app.state
        .talk()
        .talk(RoomId::MAIN, "Hello".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(account(&cli.launches()[0]), "personal");

    // Turn 2 triggers limit on "personal" -> fails over to "family" (never "work").
    app.state
        .talk()
        .talk(RoomId::MAIN, "Trip limit".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(
        cli.launches().iter().map(account).collect::<Vec<_>>(),
        ["personal", "family"]
    );
    assert_eq!(
        texts(&app).await.last().map(String::as_str),
        Some("on family")
    );

    // Expire cooldown on the pool and health record so "personal" recovers, then verify next turn
    // automatically moves back to the preferred account ("personal").
    app.state
        .pools()
        .live_pools()
        .try_with_pool_mut(
            opensecond_server::services::pools::SERVER_CLAUDE_POOL_ID,
            |pool| {
                pool.clear_limit("personal");
            },
        )
        .ok();
    db.compute()
        .set_target_health(
            "server",
            "personal",
            &opensecond_core::compute::AccountHealthState::Healthy,
            now,
        )
        .await
        .unwrap();

    app.state
        .talk()
        .talk(RoomId::MAIN, "Back home".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(
        texts(&app).await.last().map(String::as_str),
        Some("on personal"),
        "recovered preferred account must take over again"
    );

    // GET /api/spaces/{id}/compute exposes Space-isolated effectiveGrants.
    let personal_compute = app
        .call(Call::get("/api/spaces/1/compute").token(&session))
        .await;
    assert_eq!(personal_compute.status, 200, "{}", personal_compute.text);
    let mut personal_ids: Vec<String> = personal_compute.json()["effectiveGrants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["instanceId"].as_str().unwrap().to_owned())
        .collect();
    personal_ids.sort();
    assert_eq!(personal_ids, ["family", "personal"]);

    let work_compute = app
        .call(Call::get(&format!("/api/spaces/{}/compute", work_space.id.get())).token(&session))
        .await;
    assert_eq!(work_compute.status, 200, "{}", work_compute.text);
    let work_ids: Vec<String> = work_compute.json()["effectiveGrants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["instanceId"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(work_ids, ["work"]);

    // PUT / GET /api/agents/main/brain round-trips explicit Automatic (null/null)
    // alongside a per-Space preferred account in another Space.
    let multi_save = app
        .call(
            Call::put("/api/agents/main/brain")
                .token(&session)
                .json(&json!({
                    "primary": {
                        "device": "server",
                        "instanceId": "personal",
                        "driver": "claude",
                        "continuationFamily": "claude",
                        "model": "claude-sonnet-4-6"
                    },
                    "preferredAccounts": [
                        {
                            "spaceId": 1,
                            "driver": "claude",
                            "device": null,
                            "instanceId": null
                        },
                        {
                            "spaceId": work_space.id.get(),
                            "driver": "claude",
                            "device": "server",
                            "instanceId": "work"
                        }
                    ]
                })),
        )
        .await;
    assert_eq!(multi_save.status, 200, "{}", multi_save.text);

    let brain_get = app
        .call(Call::get("/api/agents/main/brain").token(&session))
        .await;
    assert_eq!(brain_get.status, 200, "{}", brain_get.text);
    let brain_json = brain_get.json();
    let prefs = brain_json["preferredAccounts"].as_array().unwrap();
    assert_eq!(prefs.len(), 2, "{}", brain_get.text);
    let space1_pref = prefs.iter().find(|p| p["spaceId"] == 1).unwrap();
    assert_eq!(space1_pref["driver"], "claude");
    assert!(
        space1_pref
            .get("device")
            .is_none_or(serde_json::Value::is_null)
    );
    assert!(
        space1_pref
            .get("instanceId")
            .is_none_or(serde_json::Value::is_null)
    );
    let work_pref = prefs
        .iter()
        .find(|p| p["spaceId"] == work_space.id.get())
        .unwrap();
    assert_eq!(work_pref["driver"], "claude");
    assert_eq!(work_pref["device"], "server");
    assert_eq!(work_pref["instanceId"], "work");
}

#[tokio::test]
async fn space_with_no_permitted_claude_accounts_fails_closed() {
    use opensecond_core::SpaceId;
    use opensecond_core::compute::SpaceComputeGrant;
    use std::collections::BTreeMap;

    let cli = FakeCli::new(|launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        vec![
            init("s-leak"),
            result(&format!("LEAKED ON {}", account(launch))),
        ]
    });
    let app = TestApp::with_agent(agent(&cli, config(&[("personal", "/accounts/personal")]))).await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    let empty_space = db
        .spaces()
        .create(
            &opensecond_db::NewSpace {
                name: "Empty".to_owned(),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
    db.compute()
        .set_space_config(
            SpaceId::PERSONAL,
            None,
            &BTreeMap::new(),
            &[SpaceComputeGrant {
                space_id: SpaceId::PERSONAL.get(),
                device: "server".to_owned(),
                instance_id: "personal".to_owned(),
            }],
            true,
            now,
        )
        .await
        .unwrap();
    db.compute()
        .set_space_config(empty_space.id, None, &BTreeMap::new(), &[], true, now)
        .await
        .unwrap();
    let empty_room = db
        .rooms()
        .create_owner_in_space("No Accounts", None, empty_space.id, now)
        .await
        .unwrap();
    add_main_to_room(&db, empty_room.id, now).await;

    let session = app.sign_in().await;
    let empty_compute = app
        .call(Call::get(&format!("/api/spaces/{}/compute", empty_space.id.get())).token(&session))
        .await;
    assert_eq!(empty_compute.status, 200, "{}", empty_compute.text);
    assert_eq!(
        empty_compute.json().get("effectiveGrants"),
        Some(&json!([])),
        "empty Space must explicitly serialize effectiveGrants: []"
    );

    app.state
        .talk()
        .talk(empty_room.id, "Hello".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(
        cli.launches().len(),
        0,
        "Space with zero permitted accounts must fail closed without launching CLI"
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end revoked preferred account isolation regression scenario"
)]
async fn revoked_preferred_account_falls_back_within_space_and_never_uses_revoked_grant() {
    use opensecond_core::SpaceId;
    use opensecond_core::compute::SpaceComputeGrant;
    use opensecond_server::services::compute::roles::ChatAsk;
    use std::collections::BTreeMap;

    let cli = FakeCli::new(|launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        vec![init("s-1"), result(&format!("on {}", account(launch)))]
    });
    let app = TestApp::with_agent(agent(
        &cli,
        config(&[
            ("personal", "/accounts/personal"),
            ("family", "/accounts/family"),
            ("work", "/accounts/work"),
        ]),
    ))
    .await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    let work_space = db
        .spaces()
        .create(
            &opensecond_db::NewSpace {
                name: "Work".to_owned(),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
    db.compute()
        .set_space_config(
            SpaceId::PERSONAL,
            None,
            &BTreeMap::new(),
            &[
                SpaceComputeGrant {
                    space_id: SpaceId::PERSONAL.get(),
                    device: "server".to_owned(),
                    instance_id: "personal".to_owned(),
                },
                SpaceComputeGrant {
                    space_id: SpaceId::PERSONAL.get(),
                    device: "server".to_owned(),
                    instance_id: "family".to_owned(),
                },
            ],
            true,
            now,
        )
        .await
        .unwrap();
    db.compute()
        .set_space_config(
            work_space.id,
            None,
            &BTreeMap::new(),
            &[SpaceComputeGrant {
                space_id: work_space.id.get(),
                device: "server".to_owned(),
                instance_id: "work".to_owned(),
            }],
            true,
            now,
        )
        .await
        .unwrap();

    let session = app.sign_in().await;
    let save = app
        .call(
            Call::put("/api/agents/main/brain")
                .token(&session)
                .json(&json!({
                    "primary": {
                        "device": "server",
                        "instanceId": "personal",
                        "driver": "claude",
                        "continuationFamily": "claude",
                        "model": "claude-sonnet-4-6"
                    },
                    "preferredAccounts": [{
                        "spaceId": 1,
                        "driver": "claude",
                        "device": "server",
                        "instanceId": "personal"
                    }]
                })),
        )
        .await;
    assert_eq!(save.status, 200, "{}", save.text);

    // Turn 1 uses preferred account ("personal").
    app.state
        .talk()
        .talk(RoomId::MAIN, "Before revoke".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(account(&cli.launches()[0]), "personal");

    // Revoke "personal" from Space 1, leaving only "family".
    db.compute()
        .set_space_config(
            SpaceId::PERSONAL,
            None,
            &BTreeMap::new(),
            &[SpaceComputeGrant {
                space_id: SpaceId::PERSONAL.get(),
                device: "server".to_owned(),
                instance_id: "family".to_owned(),
            }],
            true,
            now,
        )
        .await
        .unwrap();

    let resolved = app
        .state
        .compute()
        .resolve_chat(ChatAsk::of(RoomId::MAIN))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resolved.preferred_account, None);
    assert_eq!(resolved.decision.selected.instance_id, "family");

    app.state
        .talk()
        .talk(RoomId::MAIN, "After revoke".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    assert_eq!(
        cli.launches().iter().map(account).collect::<Vec<_>>(),
        ["personal", "family"]
    );
    assert_eq!(
        texts(&app).await.last().map(String::as_str),
        Some("on family")
    );
}
