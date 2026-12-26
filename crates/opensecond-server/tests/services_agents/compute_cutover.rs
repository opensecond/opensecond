//! Service-level integration tests for Compute Cutover: idempotent legacy startup migration,
//! hysteresis failover & recovery, lossless cross-engine handoff (preserving git worktree +
//! checklist + secret scrubbing + fencing), and quota-aware swarm gating & `[Swarm Budget]` briefs.
#![expect(
    clippy::too_many_lines,
    reason = "integration tests assert domain state and database side effects explicitly"
)]

use std::collections::BTreeMap;

use jiff::Timestamp;
use opensecond_core::SpaceId;
use opensecond_core::compute::{
    ActorKind, AgentBrain, ComputePolicy, ComputeTarget, CostClass, DriverKind,
    GitWorktreeSnapshot, PolicyTier, PoolHeadroomSummary, QuotaHit, SpaceComputeGrant, SwarmCaps,
    SwarmDecision, SwarmDemand, SwarmMode, WorkerProfile, decide_swarm_mode,
    render_swarm_budget_block,
};
use opensecond_core::task::Who;
use opensecond_core::task::plan::NewStep;
use opensecond_db::{Database, NewTask, SettingKey};
use opensecond_server::services::compute::handoff::{HandoffPlan, HandoffPlanRequest};
use opensecond_server::services::compute::roles::{ChatAsk, WorkResolution};
use opensecond_server::services::compute::{
    ComputeError, PERSONAL_CHAT_POLICY_ID, PERSONAL_CODING_POLICY_ID, WorkerComputeAsk,
};
use serde_json::json;

use crate::common::TestApp;

fn sample_claude(device: &str, id: &str) -> ComputeTarget {
    ComputeTarget {
        device: device.to_owned(),
        instance_id: id.to_owned(),
        driver: DriverKind::Claude,
        continuation_family: "claude".to_owned(),
        model: "claude-sonnet-4-6".to_owned(),
        options: BTreeMap::new(),
        cost_class: CostClass::IncludedQuota,
        supports_native_swarm: true,
        supports_guarded_gate: true,
    }
}

fn sample_codex(device: &str, id: &str) -> ComputeTarget {
    ComputeTarget {
        device: device.to_owned(),
        instance_id: id.to_owned(),
        driver: DriverKind::Codex,
        continuation_family: format!("codex:{id}"),
        model: "gpt-5.4".to_owned(),
        options: BTreeMap::new(),
        cost_class: CostClass::IncludedQuota,
        supports_native_swarm: false,
        supports_guarded_gate: true,
    }
}

fn setup_mixed_providers(app: &TestApp) {
    app.runners.on(&[("build", "Build box", "token-build")]);
    app.runners.answer(
        "build",
        "/providers",
        json!({
            "instances": [
                {
                    "id": "claude-a",
                    "driver": "claude",
                    "device": "build",
                    "label": "Claude A",
                    "initials": "CA",
                    "enabled": true,
                    "order": 1,
                    "health": { "installed": true, "version": "2.1.341", "auth": "authenticated" },
                    "source": "runner"
                },
                {
                    "id": "codex-a",
                    "driver": "codex",
                    "device": "build",
                    "label": "Codex A",
                    "initials": "CX",
                    "enabled": true,
                    "order": 2,
                    "health": { "installed": true, "version": "0.1.0", "auth": "authenticated" },
                    "source": "runner"
                }
            ]
        }),
    );
}

#[tokio::test]
async fn legacy_migration_is_idempotent_and_preserves_explicit_overrides() {
    let app = TestApp::new().await;
    setup_mixed_providers(&app);

    let db = Database::connect(&app.url).await.unwrap();
    let migrated_key: SettingKey<bool> = SettingKey::new("compute_cutover_migrated_v1");
    let room_account_key: SettingKey<String> = SettingKey::new("roomAccount:1");
    let picker_1_key: SettingKey<serde_json::Value> = SettingKey::new("picker:1");

    // Remove startup migration sentinel & bootstrap rows to simulate pre-cutover state.
    db.settings().remove(&migrated_key).await.unwrap();
    let _ = db
        .compute()
        .delete_policy(PERSONAL_CODING_POLICY_ID)
        .await
        .unwrap();
    let _ = db
        .compute()
        .delete_policy(PERSONAL_CHAT_POLICY_ID)
        .await
        .unwrap();
    let _ = db.compute().delete_brain("main").await.unwrap();

    // Seed legacy picker/pin settings.
    db.settings()
        .set(&room_account_key, &"claude-a".to_owned())
        .await
        .unwrap();
    let legacy_tasks_key: SettingKey<serde_json::Value> = SettingKey::new("picker-default-tasks");
    let legacy_chat_key: SettingKey<serde_json::Value> = SettingKey::new("picker-default-chat");
    db.settings()
        .set(
            &legacy_tasks_key,
            &json!({
                "instanceId": "codex-a",
                "device": "build",
                "driver": "codex",
                "model": "gpt-5.4"
            }),
        )
        .await
        .unwrap();
    db.settings()
        .set(
            &legacy_chat_key,
            &json!({
                "instanceId": "claude-a",
                "device": "build",
                "driver": "claude",
                "model": "claude-sonnet-4-6"
            }),
        )
        .await
        .unwrap();
    db.settings()
        .set(
            &picker_1_key,
            &json!({
                "instanceId": "claude-a",
                "device": "build",
                "driver": "claude",
                "model": "claude-sonnet-4-6"
            }),
        )
        .await
        .unwrap();

    app.state.compute().migrate_legacy().await.unwrap();

    // Legacy `roomAccount:*` keys are scrubbed and Personal policies + main Brain exist.
    assert_eq!(
        db.settings().list_prefix("roomAccount:").await.unwrap(),
        Vec::<(String, String)>::new()
    );
    let coding = db
        .compute()
        .get_policy(PERSONAL_CODING_POLICY_ID)
        .await
        .unwrap()
        .expect("personal-coding migrated");
    assert_eq!(coding.policy.tiers[0].target.instance_id, "codex-a");
    let chat = db
        .compute()
        .get_policy(PERSONAL_CHAT_POLICY_ID)
        .await
        .unwrap()
        .expect("personal-chat migrated");
    assert_eq!(chat.policy.tiers[0].target.instance_id, "claude-a");
    assert!(db.compute().get_brain("main").await.unwrap().is_some());
    assert_ne!(
        db.compute()
            .list_space_grants(SpaceId::PERSONAL)
            .await
            .unwrap(),
        Vec::new()
    );

    // Override label, re-run migration, and verify idempotence without clobbering user edit.
    let mut customized = coding.policy.clone();
    customized.label = "User Customized Coding".to_owned();
    db.compute()
        .upsert_policy(&customized, app.clock_now())
        .await
        .unwrap();

    app.state.compute().migrate_legacy().await.unwrap();
    let after = db
        .compute()
        .get_policy(PERSONAL_CODING_POLICY_ID)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.policy.label, "User Customized Coding");
    assert_eq!(db.compute().list_policies().await.unwrap().len(), 2);
}

#[tokio::test]
async fn hysteresis_failover_and_recovery_prevents_thrashing() {
    let app = TestApp::new().await;
    setup_mixed_providers(&app);

    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    let policy = ComputePolicy {
        id: "hyst-policy".to_owned(),
        label: "Hysteresis Policy".to_owned(),
        tiers: vec![
            PolicyTier {
                priority: 1,
                target: sample_claude("build", "claude-a"),
                opt_in_only: false,
            },
            PolicyTier {
                priority: 2,
                target: sample_codex("build", "codex-a"),
                opt_in_only: false,
            },
        ],
        max_cooldown_ms: 120_000,
        allow_cross_provider_handoff: true,
    };
    db.compute().upsert_policy(&policy, now).await.unwrap();
    let mut worker_policies = BTreeMap::new();
    worker_policies.insert(WorkerProfile::Coding, policy.id.clone());
    db.compute()
        .set_space_config(
            SpaceId::PERSONAL,
            Some(&policy.id),
            &worker_policies,
            &[
                SpaceComputeGrant {
                    space_id: SpaceId::PERSONAL.get(),
                    device: "build".to_owned(),
                    instance_id: "claude-a".to_owned(),
                },
                SpaceComputeGrant {
                    space_id: SpaceId::PERSONAL.get(),
                    device: "build".to_owned(),
                    instance_id: "codex-a".to_owned(),
                },
            ],
            true,
            now,
        )
        .await
        .unwrap();

    // Healthy state selects primary tier (`claude-a`).
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Implement routing".to_owned(),
                ..NewTask::default()
            },
            Who::Assistant,
            now,
        )
        .await
        .unwrap();
    let first = app
        .state
        .compute()
        .resolve_task_worker(WorkerComputeAsk {
            task: &task,
            profile: WorkerProfile::Coding,
            swarm_demand: None,
            swarm_caps: SwarmCaps::default(),
            fence_token: Some(1),
            exclude_targets: Vec::new(),
            work: None,
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.decision.selected.instance_id, "claude-a");

    // Quota hit places `claude-a` in cooldown; resolver shifts to `codex-a`.
    let _health = app
        .state
        .compute()
        .record_quota_hit(
            "build",
            "claude-a",
            &QuotaHit {
                kind: "rate_limit".to_owned(),
                retry_after_ms: Some(60_000),
                reset_at_ms: None,
                message: "rate limited".to_owned(),
            },
            120_000,
        )
        .await
        .unwrap();
    let second = app
        .state
        .compute()
        .resolve_task_worker(WorkerComputeAsk {
            task: &task,
            profile: WorkerProfile::Coding,
            swarm_demand: None,
            swarm_caps: SwarmCaps::default(),
            fence_token: Some(2),
            exclude_targets: Vec::new(),
            work: None,
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.decision.selected.instance_id, "codex-a");

    // Advance clock past 60s cooldown + recovering window so `claude-a` recovers cleanly.
    app.advance_minutes(30);
    let recovered = app
        .state
        .compute()
        .resolve_task_worker(WorkerComputeAsk {
            task: &task,
            profile: WorkerProfile::Coding,
            swarm_demand: None,
            swarm_caps: SwarmCaps::default(),
            fence_token: Some(3),
            exclude_targets: Vec::new(),
            work: None,
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recovered.decision.selected.instance_id, "claude-a");
}

#[tokio::test]
async fn lossless_cross_engine_handoff_preserves_worktree_plan_and_scrubs_secrets() {
    let app = TestApp::new().await;
    setup_mixed_providers(&app);

    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Refactor auth flow".to_owned(),
                body: Some("Complete the backend migration safely.".to_owned()),
                ..NewTask::default()
            },
            Who::Assistant,
            now,
        )
        .await
        .unwrap();
    db.tasks()
        .set_plan(
            task.id,
            &[
                NewStep {
                    title: "Update core schema".to_owned(),
                    state: None,
                    note: None,
                    link: None,
                    steps: Vec::new(),
                },
                NewStep {
                    title: "Run integration suite".to_owned(),
                    state: None,
                    note: None,
                    link: None,
                    steps: Vec::new(),
                },
            ],
            None,
            Who::Assistant,
            now,
        )
        .await
        .unwrap();
    db.tasks()
        .note(
            task.id,
            Who::Assistant,
            "Debug note with sensitive redacted-canary-value-99421 inside trace",
            now,
        )
        .await
        .unwrap();

    let policy = ComputePolicy {
        id: "handoff-policy".to_owned(),
        label: "Cross Engine Handoff".to_owned(),
        tiers: vec![
            PolicyTier {
                priority: 1,
                target: sample_claude("build", "claude-a"),
                opt_in_only: false,
            },
            PolicyTier {
                priority: 2,
                target: sample_codex("build", "codex-a"),
                opt_in_only: false,
            },
        ],
        max_cooldown_ms: 900_000,
        allow_cross_provider_handoff: true,
    };
    db.compute()
        .set_space_config(
            SpaceId::PERSONAL,
            Some(&policy.id),
            &BTreeMap::new(),
            &[
                SpaceComputeGrant {
                    space_id: SpaceId::PERSONAL.get(),
                    device: "build".to_owned(),
                    instance_id: "claude-a".to_owned(),
                },
                SpaceComputeGrant {
                    space_id: SpaceId::PERSONAL.get(),
                    device: "build".to_owned(),
                    instance_id: "codex-a".to_owned(),
                },
            ],
            true,
            now,
        )
        .await
        .unwrap();
    db.compute().upsert_policy(&policy, now).await.unwrap();

    let worktree = GitWorktreeSnapshot {
        worktree_path: "/tmp/wt-task-auth".to_owned(),
        branch: "feat/auth-migration".to_owned(),
        base_sha: "abc111".to_owned(),
        head_sha: "def222".to_owned(),
        staged_files: vec!["crates/auth/src/lib.rs".to_owned()],
        unstaged_diff_stat: "crates/auth/src/lib.rs | 12 +++---".to_owned(),
        untracked_files: vec!["crates/auth/tests/handoff.rs".to_owned()],
    };
    let canary = "redacted-canary-value-99421".to_owned();
    let plan = app
        .state
        .compute()
        .plan_handoff(HandoffPlanRequest {
            task: &task,
            from_target: &sample_claude("build", "claude-a"),
            quota_hit: &QuotaHit {
                kind: "rate_limit".to_owned(),
                retry_after_ms: Some(120_000),
                reset_at_ms: Some(Timestamp::now().as_millisecond() + 120_000),
                message: "claude-a limit with redacted-canary-value-99421".to_owned(),
            },
            worktree: Some(worktree),
            failed_targets: vec![("build".to_owned(), "claude-a".to_owned())],
            fence_token: 7,
            actor: ActorKind::TaskWorker {
                profile: WorkerProfile::Coding,
                task_id: task.id.get(),
            },
            policy: policy.clone(),
            swarm_demand: None,
            swarm_caps: SwarmCaps::default(),
            room_id: None,
            session_id: Some("w-sess-1".to_owned()),
            extra_secrets: &[canary],
        })
        .await
        .unwrap();

    match plan {
        HandoffPlan::CrossEngine {
            decision,
            directive,
            handoff,
            ..
        } => {
            assert_eq!(decision.selected.instance_id, "codex-a");
            assert_eq!(directive.fence_token, Some(7));
            assert_eq!(handoff.fence_token, 7);
            assert_eq!(handoff.worktree_path.as_deref(), Some("/tmp/wt-task-auth"));
            assert_eq!(handoff.branch.as_deref(), Some("feat/auth-migration"));
            assert!(
                handoff.user_turn_envelope.contains("Update core schema"),
                "{}",
                handoff.user_turn_envelope
            );
            assert!(
                handoff.user_turn_envelope.contains("Run integration suite"),
                "{}",
                handoff.user_turn_envelope
            );
            assert!(
                handoff
                    .user_turn_envelope
                    .contains("crates/auth/src/lib.rs"),
                "{}",
                handoff.user_turn_envelope
            );
            assert!(
                !handoff
                    .user_turn_envelope
                    .contains("redacted-canary-value-99421"),
                "canary must be scrubbed from handoff envelope: {}",
                handoff.user_turn_envelope
            );
        }
        other => panic!("expected CrossEngine handoff plan, got {other:?}"),
    }

    // When all permitted targets are exhausted, `plan_handoff` returns `Exhausted`.
    let exhausted = app
        .state
        .compute()
        .plan_handoff(HandoffPlanRequest {
            task: &task,
            from_target: &sample_codex("build", "codex-a"),
            quota_hit: &QuotaHit {
                kind: "rate_limit".to_owned(),
                retry_after_ms: Some(120_000),
                reset_at_ms: None,
                message: "codex-a limit reached".to_owned(),
            },
            worktree: None,
            failed_targets: vec![
                ("build".to_owned(), "claude-a".to_owned()),
                ("build".to_owned(), "codex-a".to_owned()),
            ],
            fence_token: 8,
            actor: ActorKind::TaskWorker {
                profile: WorkerProfile::Coding,
                task_id: task.id.get(),
            },
            policy,
            swarm_demand: None,
            swarm_caps: SwarmCaps::default(),
            room_id: None,
            session_id: Some("w-sess-2".to_owned()),
            extra_secrets: &[],
        })
        .await
        .unwrap();
    assert!(matches!(exhausted, HandoffPlan::Exhausted { .. }));
}

#[test]
fn swarm_gating_modes_and_brief_budget_block() {
    let caps = SwarmCaps::default();
    let demand = SwarmDemand {
        decomposable: true,
        ultra_requested: false,
        estimated_parts: 4,
        estimated_tokens: 400_000,
        requires_heterogeneous_profiles: false,
    };

    // Low pool headroom downgrades to `Single`.
    let low_headroom = decide_swarm_mode(
        &demand,
        &PoolHeadroomSummary {
            primary_supports_native_swarm: true,
            primary_headroom_5h_pct: 8.0,
            primary_headroom_7d_pct: 12.0,
            aggregate_headroom_5h_pct: 8.0,
            healthy_targets: 1,
            available_concurrency_slots: 1,
        },
        &caps,
    );
    assert!(matches!(low_headroom.mode, SwarmMode::Single { .. }));

    // Healthy native-swarm primary admits `NativeSwarm`.
    let native = decide_swarm_mode(
        &demand,
        &PoolHeadroomSummary {
            primary_supports_native_swarm: true,
            primary_headroom_5h_pct: 85.0,
            primary_headroom_7d_pct: 90.0,
            aggregate_headroom_5h_pct: 160.0,
            healthy_targets: 2,
            available_concurrency_slots: 4,
        },
        &caps,
    );
    assert!(matches!(native.mode, SwarmMode::NativeSwarm { .. }));

    // Non-native-swarm primary with healthy multi-target pool promotes `MacroDag`.
    let macro_dag: SwarmDecision = decide_swarm_mode(
        &SwarmDemand {
            requires_heterogeneous_profiles: true,
            ..demand
        },
        &PoolHeadroomSummary {
            primary_supports_native_swarm: false,
            primary_headroom_5h_pct: 80.0,
            primary_headroom_7d_pct: 85.0,
            aggregate_headroom_5h_pct: 220.0,
            healthy_targets: 3,
            available_concurrency_slots: 4,
        },
        &caps,
    );
    assert!(matches!(macro_dag.mode, SwarmMode::MacroDag { .. }));

    let budget = opensecond_core::compute::SwarmBudget::from_decision(&native, caps.max_run_tokens);
    let block = render_swarm_budget_block(&native, &budget);
    assert!(block.contains("[Swarm Budget]"), "{block}");
    assert!(block.contains(&native.reason), "{block}");
}

fn setup_gemini_and_claude_providers(app: &TestApp) {
    app.runners.on(&[("build", "Build box", "token-build")]);
    app.runners.answer(
        "build",
        "/providers",
        json!({
            "instances": [
                {
                    "id": "claude-a",
                    "driver": "claude",
                    "device": "build",
                    "label": "Claude A",
                    "initials": "CA",
                    "enabled": true,
                    "order": 1,
                    "health": { "installed": true, "version": "2.1.341", "auth": "authenticated" },
                    "source": "runner"
                },
                {
                    "id": "acp",
                    "driver": "acp",
                    "device": "build",
                    "label": "Antigravity",
                    "initials": "AG",
                    "enabled": true,
                    "order": 2,
                    "config": {
                        "models": [
                            "gemini-4-helium",
                            "gemini-4-helium-low",
                            "gemini-4-helium-medium",
                            "gemini-4-helium-high",
                            "gemini-4-helium-xhigh",
                            "gemini-4-neon",
                            "gemini-4-neon-low",
                            "gemini-4-neon-medium",
                            "gemini-4-neon-high",
                            "gemini-4-neon-xhigh"
                        ]
                    },
                    "health": { "installed": true, "version": "1.0.0", "auth": "authenticated" },
                    "source": "runner"
                }
            ]
        }),
    );
}

fn sample_acp(device: &str, id: &str, model: &str) -> ComputeTarget {
    ComputeTarget {
        device: device.to_owned(),
        instance_id: id.to_owned(),
        driver: DriverKind::Acp,
        continuation_family: format!("acp:{id}"),
        model: model.to_owned(),
        options: BTreeMap::new(),
        cost_class: CostClass::IncludedQuota,
        supports_native_swarm: false,
        supports_guarded_gate: true,
    }
}

#[tokio::test]
async fn two_role_brain_lowers_events_routes_work_and_enforces_strict_provider() {
    let app = TestApp::new().await;
    setup_gemini_and_claude_providers(&app);

    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    let mixed = ComputePolicy {
        id: "mixed-policy".to_owned(),
        label: "Mixed Policy".to_owned(),
        tiers: vec![
            PolicyTier {
                priority: 0,
                target: sample_claude("build", "claude-a"),
                opt_in_only: false,
            },
            PolicyTier {
                priority: 1,
                target: sample_acp("build", "acp", "gemini-4-helium"),
                opt_in_only: false,
            },
        ],
        max_cooldown_ms: 120_000,
        allow_cross_provider_handoff: true,
    };
    db.compute().upsert_policy(&mixed, now).await.unwrap();
    db.compute()
        .set_space_config(
            SpaceId::PERSONAL,
            Some("mixed-policy"),
            &BTreeMap::from([(WorkerProfile::Coding, "mixed-policy".to_owned())]),
            &[
                SpaceComputeGrant {
                    space_id: 1,
                    device: "build".to_owned(),
                    instance_id: "claude-a".to_owned(),
                },
                SpaceComputeGrant {
                    space_id: 1,
                    device: "build".to_owned(),
                    instance_id: "acp".to_owned(),
                },
            ],
            true,
            now,
        )
        .await
        .unwrap();

    db.compute()
        .set_brain(
            &AgentBrain {
                agent_id: "main".to_owned(),
                primary: Some(sample_acp("build", "acp", "gemini-4-helium")),
                policy_id: Some("mixed-policy".to_owned()),
                options: BTreeMap::from([("effort".to_owned(), "medium".to_owned())]),
                work: Some(sample_acp("build", "acp", "gemini-4-neon")),
                work_options: BTreeMap::from([("effort".to_owned(), "high".to_owned())]),
                low_effort_events: true,
                strict_provider: true,
                preferred_accounts: Vec::new(),
                mode: None,
                updated_at: None,
            },
            now,
        )
        .await
        .unwrap();

    let compute = app.state.compute();
    let user_turn = compute
        .resolve_chat(ChatAsk::of(opensecond_core::RoomId::MAIN))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(user_turn.decision.selected.driver, DriverKind::Acp);
    assert_eq!(user_turn.decision.selected.model, "gemini-4-helium-medium");
    assert!(user_turn.strict_provider);

    let event_turn = compute
        .resolve_chat(ChatAsk {
            room: opensecond_core::RoomId::MAIN,
            agent: None,
            event: true,
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(event_turn.decision.selected.driver, DriverKind::Acp);
    assert_eq!(event_turn.decision.selected.model, "gemini-4-helium-low");
    assert_eq!(
        event_turn.options.get("effort").map(String::as_str),
        Some("low")
    );

    // Work role resolves ahead of the mixed Claude-first Space policy.
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Build two-role picker".to_owned(),
                ..NewTask::default()
            },
            Who::Assistant,
            now,
        )
        .await
        .unwrap();
    let work_res = compute
        .resolve_agent_work(
            &opensecond_core::agents::AgentId::MAIN,
            Some(opensecond_core::RoomId::MAIN),
            "build",
        )
        .await
        .unwrap();
    let WorkResolution::Target(work_target) = work_res.clone() else {
        panic!("expected explicit work target, got {work_res:?}");
    };
    assert_eq!(work_target.target.model, "gemini-4-neon-high");
    assert!(work_target.strict_provider);
    assert_eq!(work_target.account(), None);

    let worker = compute
        .resolve_task_worker(WorkerComputeAsk {
            task: &task,
            profile: WorkerProfile::Coding,
            swarm_demand: None,
            swarm_caps: SwarmCaps::default(),
            fence_token: Some(1),
            exclude_targets: Vec::new(),
            work: Some(work_res),
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(worker.decision.selected.driver, DriverKind::Acp);
    assert_eq!(worker.decision.selected.model, "gemini-4-neon-high");
    assert!(!worker.policy.allow_cross_provider_handoff);

    // Exhaust ACP: strict_provider refuses instead of silently falling back to Claude.
    let _health = compute
        .record_quota_hit(
            "build",
            "acp",
            &QuotaHit {
                kind: "rate_limit".to_owned(),
                retry_after_ms: Some(60_000),
                reset_at_ms: None,
                message: "quota hit".to_owned(),
            },
            120_000,
        )
        .await
        .unwrap();

    let locked_chat = compute
        .resolve_chat(ChatAsk::of(opensecond_core::RoomId::MAIN))
        .await;
    assert!(
        matches!(locked_chat, Err(ComputeError::Routing(_))),
        "strict provider must not fall back to Claude: {locked_chat:?}"
    );

    let handoff = compute
        .plan_handoff(HandoffPlanRequest {
            task: &task,
            from_target: &worker.decision.selected,
            quota_hit: &QuotaHit {
                kind: "rate_limit".to_owned(),
                retry_after_ms: Some(60_000),
                reset_at_ms: None,
                message: "quota hit".to_owned(),
            },
            worktree: None,
            failed_targets: vec![("build".to_owned(), "acp".to_owned())],
            fence_token: 2,
            actor: ActorKind::TaskWorker {
                profile: WorkerProfile::Coding,
                task_id: task.id.get(),
            },
            policy: worker.policy,
            swarm_demand: None,
            swarm_caps: SwarmCaps::default(),
            room_id: None,
            session_id: Some("w-sess-acp".to_owned()),
            extra_secrets: &[],
        })
        .await
        .unwrap();
    assert!(
        matches!(handoff, HandoffPlan::Exhausted { .. }),
        "strict provider handoff must exhaust instead of falling back to Claude"
    );
}

#[tokio::test]
async fn preferred_account_rejects_mismatched_driver_and_accepts_claude_http_pair() {
    use opensecond_api::compute::{AgentBrainWrite, AgentPreferredAccountDto, DriverKindDto};

    let app = TestApp::new().await;
    setup_mixed_providers(&app);

    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    db.compute()
        .set_space_config(
            SpaceId::PERSONAL,
            None,
            &BTreeMap::new(),
            &[
                SpaceComputeGrant {
                    space_id: SpaceId::PERSONAL.get(),
                    device: "build".to_owned(),
                    instance_id: "claude-a".to_owned(),
                },
                SpaceComputeGrant {
                    space_id: SpaceId::PERSONAL.get(),
                    device: "build".to_owned(),
                    instance_id: "codex-a".to_owned(),
                },
            ],
            true,
            now,
        )
        .await
        .unwrap();

    let codex_on_claude = AgentBrainWrite {
        preferred_accounts: Some(vec![AgentPreferredAccountDto {
            space_id: 1,
            driver: DriverKindDto::Codex,
            device: Some("build".to_owned()),
            instance_id: Some("claude-a".to_owned()),
        }]),
        ..AgentBrainWrite::default()
    };
    let err = app
        .state
        .compute()
        .set_agent_brain("main", &codex_on_claude)
        .await;
    assert!(
        matches!(err, Err(ComputeError::Invalid(_))),
        "expected Invalid for codex pref pointing to claude-a, got {err:?}"
    );

    let claude_on_codex = AgentBrainWrite {
        preferred_accounts: Some(vec![AgentPreferredAccountDto {
            space_id: 1,
            driver: DriverKindDto::Claude,
            device: Some("build".to_owned()),
            instance_id: Some("codex-a".to_owned()),
        }]),
        ..AgentBrainWrite::default()
    };
    let err = app
        .state
        .compute()
        .set_agent_brain("main", &claude_on_codex)
        .await;
    assert!(
        matches!(err, Err(ComputeError::Invalid(_))),
        "expected Invalid for claude pref pointing to codex-a, got {err:?}"
    );

    let http_on_claude = AgentBrainWrite {
        preferred_accounts: Some(vec![AgentPreferredAccountDto {
            space_id: 1,
            driver: DriverKindDto::Http,
            device: Some("build".to_owned()),
            instance_id: Some("claude-a".to_owned()),
        }]),
        ..AgentBrainWrite::default()
    };
    let saved = app
        .state
        .compute()
        .set_agent_brain("main", &http_on_claude)
        .await;
    assert!(
        saved.is_ok(),
        "expected http pref pointing to claude-a to match, got {saved:?}"
    );
}
