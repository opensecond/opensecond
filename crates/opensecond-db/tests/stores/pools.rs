//! Unified failover pools and failover history timeline against SQLite.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure here fails the test that called them"
)]

use opensecond_core::RoomId;
use opensecond_core::failover::FailoverEvent;
use opensecond_core::providers::continuation::ContinuationOutcome;
use opensecond_core::providers::pools::{DEFAULT_COOLDOWN_SECS, PoolId, PoolMember, PoolPolicy};
use opensecond_core::providers::{DriverKind, InstanceId};
use opensecond_db::{
    FailoverQuery, LEGACY_MODE_POLICY, LEGACY_REMOVED_AGENT_ACCOUNTS, MODE_POLICY,
    REMOVED_AGENT_ACCOUNTS,
};

use crate::common::{at, database};

fn id(s: &str) -> InstanceId {
    InstanceId::new(s).unwrap()
}

fn sample_policy() -> PoolPolicy {
    PoolPolicy {
        id: PoolId::new("codex-home").unwrap(),
        label: "Codex Home".to_owned(),
        continuation_family: "codex:~/.codex".to_owned(),
        driver: DriverKind::Codex,
        device: Some("runner".to_owned()),
        groups: vec!["work".to_owned()],
        groups_only: false,
        enabled: true,
        default_cooldown_secs: DEFAULT_COOLDOWN_SECS,
        relink_on_failover: true,
        members: vec![
            PoolMember {
                instance_id: id("codex-2"),
                device: "runner".to_owned(),
                order: 2,
                groups: Vec::new(),
                groups_only: false,
                opt_in: true,
                enabled: true,
            },
            PoolMember {
                instance_id: id("codex-1"),
                device: "runner".to_owned(),
                order: 1,
                groups: Vec::new(),
                groups_only: false,
                opt_in: false,
                enabled: true,
            },
        ],
    }
}

#[tokio::test]
async fn pools_crud_and_seed_if_absent_round_trip() {
    let (_dir, db) = database().await;
    let pools = db.pools();
    let mut policy = sample_policy();

    assert!(pools.seed_if_absent(&policy, at(1)).await.unwrap());
    // Second seed never overwrites an existing pool.
    let mut altered = policy.clone();
    altered.label = "Overwritten".to_owned();
    assert!(!pools.seed_if_absent(&altered, at(2)).await.unwrap());

    let loaded = pools.get("codex-home").await.unwrap().unwrap();
    assert_eq!(loaded.policy.label, "Codex Home");
    assert_eq!(loaded.created_at, at(1));
    assert_eq!(
        loaded
            .policy
            .members
            .iter()
            .map(|m| m.instance_id.as_str())
            .collect::<Vec<_>>(),
        ["codex-1", "codex-2"]
    );

    policy.label = "Codex Primary".to_owned();
    policy.default_cooldown_secs = 900;
    let updated = pools.upsert(&policy, at(5)).await.unwrap();
    assert_eq!(updated.created_at, at(1));
    assert_eq!(updated.updated_at, at(5));
    assert_eq!(updated.policy.default_cooldown_secs, 900);
    assert_eq!(pools.all().await.unwrap().len(), 1);

    assert!(pools.delete("codex-home").await.unwrap());
    assert!(!pools.delete("codex-home").await.unwrap());
    assert_eq!(pools.all().await.unwrap(), []);
}

fn event(
    at_mins: i64,
    pool_id: &str,
    device: &str,
    room_id: Option<RoomId>,
    from: &str,
    to: Option<&str>,
    outcome: ContinuationOutcome,
) -> FailoverEvent {
    FailoverEvent {
        id: 0,
        at: at(at_mins),
        pool_id: pool_id.to_owned(),
        continuation_family: "claude".to_owned(),
        driver: DriverKind::Claude,
        device: device.to_owned(),
        room_id,
        session_id: None,
        from_instance: from.to_owned(),
        to_instance: to.map(str::to_owned),
        reason: "hit limit".to_owned(),
        outcome,
        detail: None,
        resume_at: None,
    }
}

#[tokio::test]
async fn failover_events_record_filter_and_paginate() {
    let (_dir, db) = database().await;
    let events = db.failover_events();

    let e1 = events
        .record(&event(
            10,
            "server-claude",
            "server",
            Some(RoomId::MAIN),
            "personal",
            Some("work"),
            ContinuationOutcome::Relinked,
        ))
        .await
        .unwrap();

    let mut second = event(
        20,
        "codex-home",
        "runner",
        Some(RoomId::new(2)),
        "codex-1",
        Some("codex-2"),
        ContinuationOutcome::ResumedShared,
    );
    second.continuation_family = "codex:~/.codex".to_owned();
    second.driver = DriverKind::Codex;
    second.session_id = Some("r-9".to_owned());
    let e2 = events.record(&second).await.unwrap();

    let mut third = event(
        30,
        "server-claude",
        "server",
        Some(RoomId::MAIN),
        "work",
        None,
        ContinuationOutcome::ManualReset,
    );
    third.resume_at = Some(at(3600));
    let e3 = events.record(&third).await.unwrap();

    let (page1, has_more) = events
        .query(&FailoverQuery {
            limit: 2,
            ..FailoverQuery::default()
        })
        .await
        .unwrap();
    assert!(has_more);
    assert_eq!(
        page1.iter().map(|e| e.id).collect::<Vec<_>>(),
        [e3.id, e2.id]
    );

    let (page2, has_more_2) = events
        .query(&FailoverQuery {
            before_id: Some(e2.id),
            limit: 2,
            ..FailoverQuery::default()
        })
        .await
        .unwrap();
    assert!(!has_more_2);
    assert_eq!(page2.iter().map(|e| e.id).collect::<Vec<_>>(), [e1.id]);

    let (by_instance, _) = events
        .query(&FailoverQuery {
            instance: Some("work".to_owned()),
            ..FailoverQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(
        by_instance.iter().map(|e| e.id).collect::<Vec<_>>(),
        [e3.id, e1.id]
    );

    let (by_room, _) = events
        .query(&FailoverQuery {
            room_id: Some(RoomId::new(2)),
            ..FailoverQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(by_room.len(), 1);
    assert_eq!(by_room[0].outcome, ContinuationOutcome::ResumedShared);
}

#[tokio::test]
async fn owner_policy_and_removed_accounts_support_legacy_setting_fallback() {
    let (_dir, db) = database().await;
    let settings = db.settings();

    let legacy_policy = opensecond_core::providers::ModePolicy {
        rooms: opensecond_core::providers::RuntimeMode::AutoEdits,
        agents: opensecond_core::providers::RuntimeMode::Supervised,
    };
    settings
        .set(&LEGACY_MODE_POLICY, &legacy_policy)
        .await
        .unwrap();
    assert_eq!(
        settings
            .get_with_fallback(&MODE_POLICY, &LEGACY_MODE_POLICY)
            .await
            .unwrap(),
        Some(legacy_policy)
    );
    let updated_policy = opensecond_core::providers::ModePolicy {
        rooms: opensecond_core::providers::RuntimeMode::Full,
        agents: opensecond_core::providers::RuntimeMode::AutoEdits,
    };
    settings
        .set_clearing_legacy(&MODE_POLICY, &LEGACY_MODE_POLICY, &updated_policy)
        .await
        .unwrap();
    assert_eq!(settings.get(&LEGACY_MODE_POLICY).await.unwrap(), None);
    assert_eq!(
        settings.get(&MODE_POLICY).await.unwrap(),
        Some(updated_policy)
    );

    settings
        .set(&LEGACY_REMOVED_AGENT_ACCOUNTS, &vec!["old-acct".to_owned()])
        .await
        .unwrap();
    assert_eq!(
        settings.removed_agent_accounts().await.unwrap(),
        vec!["old-acct".to_owned()]
    );
    settings
        .set_clearing_legacy(
            &REMOVED_AGENT_ACCOUNTS,
            &LEGACY_REMOVED_AGENT_ACCOUNTS,
            &vec!["new-acct".to_owned()],
        )
        .await
        .unwrap();
    assert_eq!(
        settings.get(&LEGACY_REMOVED_AGENT_ACCOUNTS).await.unwrap(),
        None
    );
    assert_eq!(
        settings.removed_agent_accounts().await.unwrap(),
        vec!["new-acct".to_owned()]
    );
    assert!(
        settings
            .remove_with_legacy(&REMOVED_AGENT_ACCOUNTS, &LEGACY_REMOVED_AGENT_ACCOUNTS)
            .await
            .unwrap()
    );
    assert_eq!(
        settings.removed_agent_accounts().await.unwrap(),
        Vec::<String>::new()
    );
}
