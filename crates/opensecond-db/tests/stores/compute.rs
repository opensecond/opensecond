use std::collections::BTreeMap;

use opensecond_core::SpaceId;
use opensecond_core::compute::{
    AccountHealthState, AgentBrain, ComputePolicy, ComputeTarget, CostClass, DriverKind,
    PolicyTier, SpaceComputeGrant, WorkerProfile,
};
use opensecond_core::providers::RuntimeMode;

use crate::common::{at, database};

fn sample_target(
    device: &str,
    instance_id: &str,
    driver: DriverKind,
    model: &str,
) -> ComputeTarget {
    ComputeTarget {
        device: device.to_owned(),
        instance_id: instance_id.to_owned(),
        driver,
        continuation_family: "claude".to_owned(),
        model: model.to_owned(),
        options: BTreeMap::from([("effort".to_owned(), "high".to_owned())]),
        cost_class: CostClass::IncludedQuota,
        supports_native_swarm: true,
        supports_guarded_gate: true,
    }
}

#[tokio::test]
async fn compute_store_policies_and_space_grants_round_trip() {
    let (_dir, db) = database().await;
    let store = db.compute();
    let t1 = at(0);
    let t2 = at(5);

    let policy = ComputePolicy {
        id: "coding-cross".to_owned(),
        label: "Coding Cross Provider".to_owned(),
        tiers: vec![
            PolicyTier {
                priority: 0,
                target: sample_target("server", "claude-1", DriverKind::Claude, "claude-opus-4-6"),
                opt_in_only: false,
            },
            PolicyTier {
                priority: 1,
                target: ComputeTarget {
                    device: "box".to_owned(),
                    instance_id: "acp".to_owned(),
                    driver: DriverKind::Acp,
                    continuation_family: "acp:acp".to_owned(),
                    model: "gemini-2.5-pro".to_owned(),
                    options: BTreeMap::new(),
                    cost_class: CostClass::IncludedQuota,
                    supports_native_swarm: false,
                    supports_guarded_gate: true,
                },
                opt_in_only: false,
            },
        ],
        max_cooldown_ms: 3_600_000,
        allow_cross_provider_handoff: true,
    };

    let created = store.upsert_policy(&policy, t1).await.unwrap();
    assert_eq!(created.created_at, t1);
    assert_eq!(created.updated_at, t1);

    let mut updated_policy = policy.clone();
    updated_policy.label = "Coding Updated".to_owned();
    let updated = store.upsert_policy(&updated_policy, t2).await.unwrap();
    assert_eq!(updated.created_at, t1);
    assert_eq!(updated.updated_at, t2);
    assert_eq!(store.list_policies().await.unwrap().len(), 1);

    let space_id = SpaceId::new(2);
    let worker_map = BTreeMap::from([(WorkerProfile::Coding, "coding-cross".to_owned())]);
    let grants = vec![SpaceComputeGrant {
        space_id: space_id.get(),
        device: "server".to_owned(),
        instance_id: "claude-1".to_owned(),
    }];
    let cfg = store
        .set_space_config(
            space_id,
            Some("coding-cross"),
            &worker_map,
            &grants,
            true,
            t1,
        )
        .await
        .unwrap();
    assert!(cfg.explicit_grants);
    assert_eq!(cfg.default_chat_policy_id.as_deref(), Some("coding-cross"));
    assert_eq!(
        cfg.worker_policies
            .get(&WorkerProfile::Coding)
            .map(String::as_str),
        Some("coding-cross")
    );
    assert_eq!(store.list_space_grants(space_id).await.unwrap(), grants);
    assert!(store.is_policy_in_use("coding-cross").await.unwrap());

    store
        .set_space_config(space_id, None, &BTreeMap::new(), &[], true, t2)
        .await
        .unwrap();
    assert!(!store.is_policy_in_use("coding-cross").await.unwrap());
    assert!(store.delete_policy("coding-cross").await.unwrap());
}

#[tokio::test]
async fn compute_store_agent_brains_and_health_ledger_round_trip() {
    let (_dir, db) = database().await;
    let store = db.compute();
    let t1 = at(0);
    let t2 = at(5);

    let policy = ComputePolicy {
        id: "lead-fallback".to_owned(),
        label: "Lead Fallback".to_owned(),
        tiers: vec![PolicyTier {
            priority: 0,
            target: sample_target("server", "claude-1", DriverKind::Claude, "claude-opus-4-6"),
            opt_in_only: false,
        }],
        max_cooldown_ms: 3_600_000,
        allow_cross_provider_handoff: true,
    };
    store.upsert_policy(&policy, t1).await.unwrap();

    let brain = AgentBrain {
        agent_id: "main".to_owned(),
        primary: Some(sample_target(
            "server",
            "claude-1",
            DriverKind::Claude,
            "claude-opus-4-6",
        )),
        policy_id: Some("lead-fallback".to_owned()),
        options: BTreeMap::from([("effort".to_owned(), "medium".to_owned())]),
        work: Some(sample_target(
            "workstation",
            "claude-2",
            DriverKind::Claude,
            "claude-opus-4-6",
        )),
        work_options: BTreeMap::from([("effort".to_owned(), "high".to_owned())]),
        low_effort_events: true,
        strict_provider: true,
        preferred_accounts: Vec::new(),
        mode: Some(RuntimeMode::Auto),
        updated_at: None,
    };
    let saved_brain = store.set_brain(&brain, t2).await.unwrap();
    assert_eq!(saved_brain.work, brain.work);
    assert_eq!(saved_brain.work_options, brain.work_options);
    assert!(saved_brain.low_effort_events);
    assert!(saved_brain.strict_provider);
    assert_eq!(saved_brain.mode, Some(RuntimeMode::Auto));
    assert_eq!(store.list_brains().await.unwrap().len(), 1);
    assert!(store.is_policy_in_use("lead-fallback").await.unwrap());

    let cooling = AccountHealthState::CoolingDown {
        until_ms: 900_000,
        reason: "five_hour".to_owned(),
        consecutive_hits: 2,
    };
    store
        .set_target_health("server", "claude-1", &cooling, t2)
        .await
        .unwrap();
    assert_eq!(
        store.get_target_health("server", "claude-1").await.unwrap(),
        Some(cooling)
    );
    assert_eq!(store.list_target_health().await.unwrap().len(), 1);
    assert!(
        store
            .delete_target_health("server", "claude-1")
            .await
            .unwrap()
    );
    assert!(store.delete_brain("main").await.unwrap());
    assert!(!store.is_policy_in_use("lead-fallback").await.unwrap());
}

#[tokio::test]
async fn setting_prefix_and_legacy_fallback_helpers_work() {
    let (_dir, db) = database().await;
    let settings = db.settings();
    let canonical: opensecond_db::SettingKey<String> = opensecond_db::SettingKey::new("demoKey");
    let legacy: opensecond_db::SettingKey<String> = opensecond_db::SettingKey::new("demo-key");

    settings.set(&legacy, &"old".to_owned()).await.unwrap();
    assert_eq!(
        settings
            .get_with_fallback(&canonical, &legacy)
            .await
            .unwrap()
            .as_deref(),
        Some("old")
    );
    settings
        .set_clearing_legacy(&canonical, &legacy, &"new".to_owned())
        .await
        .unwrap();
    assert_eq!(
        settings.get(&canonical).await.unwrap().as_deref(),
        Some("new")
    );
    assert_eq!(settings.get(&legacy).await.unwrap(), None);
    assert!(
        settings
            .remove_with_legacy(&canonical, &legacy)
            .await
            .unwrap()
    );
    assert_eq!(
        settings
            .get_with_fallback(&canonical, &legacy)
            .await
            .unwrap(),
        None
    );

    let k1: opensecond_db::SettingKey<String> =
        opensecond_db::SettingKey::named("picker:1".to_owned());
    let k2: opensecond_db::SettingKey<String> =
        opensecond_db::SettingKey::named("other:1".to_owned());
    settings.set(&k1, &"a".to_owned()).await.unwrap();
    settings.set(&k2, &"b".to_owned()).await.unwrap();
    assert_eq!(settings.list_prefix("picker:").await.unwrap().len(), 1);
    assert_eq!(settings.delete_prefix("picker:").await.unwrap(), 1);
    assert_eq!(settings.list_prefix("picker:").await.unwrap(), Vec::new());
    assert_eq!(settings.list_prefix("other:").await.unwrap().len(), 1);
}
