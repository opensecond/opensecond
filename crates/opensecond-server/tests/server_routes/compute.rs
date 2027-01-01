//! Compute routing HTTP routes (`/api/compute/*`, `/api/spaces/{id}/compute`,
//! `/api/agents/{id}/brain`), Space `ReBAC` grant isolation, preview failover, and fenced
//! `/mcp/runner` / `/mcp/hut` authorization checks.
#![expect(
    clippy::too_many_lines,
    reason = "integration tests assert explicit HTTP statuses and JSON payloads end to end"
)]

use std::collections::BTreeMap;

use opensecond_api::compute::{
    ActorKindDto, AgentBrainView, AgentBrainWrite, ComputePoliciesPage, ComputePolicyView,
    ComputePolicyWrite, ComputePreviewRequest, ComputePreviewResponse, ComputeTargetDto,
    CostClassDto, DriverKindDto, PolicyTierDto, SpaceComputeGrantDto, SpaceComputeView,
    SpaceComputeWrite, SwarmDemandDto, WorkerProfileDto,
};
use opensecond_api::error::ErrorBody;
use opensecond_api::paths;
use opensecond_core::SpaceId;
use opensecond_core::compute::QuotaHit;
use opensecond_db::{Database, NewSpace};
use opensecond_server::services::connections::catalog::Source;
use serde_json::json;

use crate::common::{Call, TestApp};

fn sample_target(
    device: &str,
    instance_id: &str,
    driver: DriverKindDto,
    continuation_family: &str,
    model: &str,
    supports_native_swarm: bool,
) -> ComputeTargetDto {
    ComputeTargetDto {
        device: device.to_owned(),
        instance_id: instance_id.to_owned(),
        driver,
        continuation_family: continuation_family.to_owned(),
        model: model.to_owned(),
        options: BTreeMap::new(),
        cost_class: CostClassDto::IncludedQuota,
        supports_native_swarm,
        supports_guarded_gate: true,
    }
}

fn claude_target(device: &str, instance_id: &str) -> ComputeTargetDto {
    sample_target(
        device,
        instance_id,
        DriverKindDto::Claude,
        "claude",
        "claude-sonnet-4-6",
        true,
    )
}

fn acp_target(device: &str, instance_id: &str) -> ComputeTargetDto {
    sample_target(
        device,
        instance_id,
        DriverKindDto::Acp,
        &format!("acp:{instance_id}"),
        "gemini-2.5-pro",
        false,
    )
}

fn setup_build_runner(app: &TestApp) {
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
                    "id": "acp-a",
                    "driver": "acp",
                    "device": "build",
                    "label": "Gemini ACP",
                    "initials": "GA",
                    "enabled": true,
                    "order": 2,
                    "health": { "installed": true, "auth": "authenticated" },
                    "source": "runner"
                }
            ]
        }),
    );
}

#[tokio::test]
pub(crate) async fn compute_policies_spaces_brains_and_preview_routes() {
    let app = TestApp::new().await;
    setup_build_runner(&app);

    // Every compute route requires a signed-in device (`401`).
    for call in [
        Call::get(paths::COMPUTE_POLICIES),
        Call::post(paths::COMPUTE_POLICIES).json(&json!({})),
        Call::put(&paths::compute_policy("p-cross")).json(&json!({})),
        Call::delete(&paths::compute_policy("p-cross")),
        Call::get(&paths::space_compute(1)),
        Call::put(&paths::space_compute(1)).json(&json!({})),
        Call::get(&paths::agent_brain("main")),
        Call::put(&paths::agent_brain("main")).json(&json!({})),
        Call::post(paths::COMPUTE_PREVIEW).json(&json!({})),
    ] {
        assert_eq!(app.call(call).await.status, 401);
    }

    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    // Bind ("build", "claude-a") exclusively to Personal Space (`1`) so another Space cannot claim it.
    let space2 = db
        .spaces()
        .create(
            &NewSpace {
                name: "Work".to_owned(),
                slug: Some("work".to_owned()),
                description: None,
                accent: None,
                default_model: None,
            },
            now,
        )
        .await
        .unwrap();
    let claude_obj = Source::Provider {
        device: "build".to_owned(),
        instance: "claude-a".to_owned(),
    }
    .object();
    db.connections()
        .set_bindings(&claude_obj, &[SpaceId::PERSONAL], now)
        .await
        .unwrap();

    // `GET /api/compute/policies` (`200`).
    let listed = app
        .call(Call::get(paths::COMPUTE_POLICIES).token(&session))
        .await;
    assert_eq!(listed.status, 200, "{}", listed.text);
    let _page: ComputePoliciesPage = listed.read_as();

    // `POST /api/compute/policies` -> `400` (empty tiers), `201`, then `409` (duplicate id).
    let invalid_policy = app
        .call(
            Call::post(paths::COMPUTE_POLICIES)
                .token(&session)
                .json(&json!({
                    "id": "bad-empty",
                    "label": "Empty",
                    "tiers": [],
                    "allowCrossProviderHandoff": true
                })),
        )
        .await;
    assert_eq!(invalid_policy.status, 400, "{}", invalid_policy.text);

    let two_tier_write = ComputePolicyWrite {
        id: Some("p-cross".to_owned()),
        label: "Cross Provider Coding".to_owned(),
        tiers: vec![
            PolicyTierDto {
                priority: 1,
                target: claude_target("build", "claude-a"),
                opt_in_only: false,
            },
            PolicyTierDto {
                priority: 2,
                target: acp_target("build", "acp-a"),
                opt_in_only: false,
            },
        ],
        max_cooldown_ms: Some(900_000),
        allow_cross_provider_handoff: true,
    };
    let created = app
        .call(
            Call::post(paths::COMPUTE_POLICIES)
                .token(&session)
                .json(&serde_json::to_value(&two_tier_write).unwrap()),
        )
        .await;
    assert_eq!(created.status, 201, "{}", created.text);
    let created_view: ComputePolicyView = created.read_as();
    assert_eq!(created_view.id, "p-cross");
    assert_eq!(created_view.tiers.len(), 2);

    let duplicate = app
        .call(
            Call::post(paths::COMPUTE_POLICIES)
                .token(&session)
                .json(&serde_json::to_value(&two_tier_write).unwrap()),
        )
        .await;
    assert_eq!(duplicate.status, 409, "{}", duplicate.text);

    // `PUT /api/compute/policies/{id}` -> `400` on invalid id, `200` on valid update.
    let bad_put_id = app
        .call(
            Call::put(&paths::compute_policy("bad!id"))
                .token(&session)
                .json(&serde_json::to_value(&two_tier_write).unwrap()),
        )
        .await;
    assert_eq!(bad_put_id.status, 400, "{}", bad_put_id.text);

    let mut updated_write = two_tier_write.clone();
    updated_write.label = "Cross Provider Coding v2".to_owned();
    let updated = app
        .call(
            Call::put(&paths::compute_policy("p-cross"))
                .token(&session)
                .json(&serde_json::to_value(&updated_write).unwrap()),
        )
        .await;
    assert_eq!(updated.status, 200, "{}", updated.text);
    assert_eq!(
        updated.read_as::<ComputePolicyView>().label,
        "Cross Provider Coding v2"
    );

    // `GET /api/spaces/{id}/compute` -> `200`, `400`, `404`.
    assert_eq!(
        app.call(Call::get(&paths::space_compute(1)).token(&session))
            .await
            .status,
        200
    );
    assert_eq!(
        app.call(Call::get(&paths::space_compute(0)).token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::get(&paths::space_compute(999_999)).token(&session))
            .await
            .status,
        404
    );

    // `PUT /api/spaces/{id}/compute` -> `400` (bad id / wildcard), `404` (unknown space / policy),
    // `403` (provider bound exclusively to Personal Space), and `200` on valid Personal config.
    assert_eq!(
        app.call(
            Call::put(&paths::space_compute(0))
                .token(&session)
                .json(&json!({ "grants": [], "workerPolicies": {} })),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::put(&paths::space_compute(1))
                .token(&session)
                .json(&json!({
                    "grants": [{ "device": "build", "instanceId": "*" }],
                    "workerPolicies": {}
                })),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::put(&paths::space_compute(999_999))
                .token(&session)
                .json(&json!({ "grants": [], "workerPolicies": {} })),
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::put(&paths::space_compute(1))
                .token(&session)
                .json(&json!({
                    "grants": [],
                    "defaultChatPolicyId": "no-such-policy",
                    "workerPolicies": {}
                })),
        )
        .await
        .status,
        404
    );

    let denied_space2 = app
        .call(
            Call::put(&paths::space_compute(space2.id.get()))
                .token(&session)
                .json(
                    &serde_json::to_value(&SpaceComputeWrite {
                        grants: vec![SpaceComputeGrantDto {
                            device: "build".to_owned(),
                            instance_id: "claude-a".to_owned(),
                        }],
                        default_chat_policy_id: Some("p-cross".to_owned()),
                        worker_policies: BTreeMap::new(),
                    })
                    .unwrap(),
                ),
        )
        .await;
    assert_eq!(denied_space2.status, 403, "{}", denied_space2.text);
    assert_eq!(
        denied_space2.read_as::<ErrorBody>().code.as_deref(),
        Some("space_compute_denied")
    );

    // Enable empty explicit grants on Space 2 (`200`) for preview exhaustion test below.
    let space2_empty = app
        .call(
            Call::put(&paths::space_compute(space2.id.get()))
                .token(&session)
                .json(
                    &serde_json::to_value(&SpaceComputeWrite {
                        grants: Vec::new(),
                        default_chat_policy_id: None,
                        worker_policies: BTreeMap::new(),
                    })
                    .unwrap(),
                ),
        )
        .await;
    assert_eq!(space2_empty.status, 200, "{}", space2_empty.text);

    // Restrict Personal Space (`1`) to `("build", "claude-a")` initially.
    let mut worker_policies = BTreeMap::new();
    worker_policies.insert(WorkerProfileDto::Coding, "p-cross".to_owned());
    let space1_set = app
        .call(
            Call::put(&paths::space_compute(1)).token(&session).json(
                &serde_json::to_value(&SpaceComputeWrite {
                    grants: vec![SpaceComputeGrantDto {
                        device: "build".to_owned(),
                        instance_id: "claude-a".to_owned(),
                    }],
                    default_chat_policy_id: Some("p-cross".to_owned()),
                    worker_policies: worker_policies.clone(),
                })
                .unwrap(),
            ),
        )
        .await;
    assert_eq!(space1_set.status, 200, "{}", space1_set.text);
    let space1_view: SpaceComputeView = space1_set.read_as();
    assert!(space1_view.explicit_grants);
    assert_eq!(space1_view.grants.len(), 1);

    // `DELETE /api/compute/policies/{id}` -> `400` bad id, `404` unknown id, `409 policy_in_use`.
    assert_eq!(
        app.call(Call::delete(&paths::compute_policy("bad!id")).token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::delete(&paths::compute_policy("missing-policy")).token(&session))
            .await
            .status,
        404
    );
    let in_use = app
        .call(Call::delete(&paths::compute_policy("p-cross")).token(&session))
        .await;
    assert_eq!(in_use.status, 409, "{}", in_use.text);
    assert_eq!(
        in_use.read_as::<ErrorBody>().code.as_deref(),
        Some("policy_in_use")
    );

    // `GET /api/agents/{id}/brain` -> `200`, `404`.
    let brain_main = app
        .call(Call::get(&paths::agent_brain("main")).token(&session))
        .await;
    assert_eq!(brain_main.status, 200, "{}", brain_main.text);
    assert_eq!(brain_main.read_as::<AgentBrainView>().agent_id, "main");
    assert_eq!(
        app.call(Call::get(&paths::agent_brain("missing-agent")).token(&session))
            .await
            .status,
        404
    );

    // `PUT /api/agents/{id}/brain` -> `400` invalid target, `403` ungranted target (`acp-a` not in Space 1 grants),
    // `404` unknown agent or unknown policy, `200` granted target.
    assert_eq!(
        app.call(
            Call::put(&paths::agent_brain("main")).token(&session).json(
                &serde_json::to_value(&AgentBrainWrite {
                    primary: Some(sample_target(
                        "build",
                        "*",
                        DriverKindDto::Claude,
                        "claude",
                        "claude-sonnet-4-6",
                        true,
                    )),
                    policy_id: Some("p-cross".to_owned()),
                    options: BTreeMap::new(),
                    mode: None,
                    ..Default::default()
                })
                .unwrap()
            ),
        )
        .await
        .status,
        400
    );
    let brain_denied = app
        .call(
            Call::put(&paths::agent_brain("main")).token(&session).json(
                &serde_json::to_value(&AgentBrainWrite {
                    primary: Some(acp_target("build", "acp-a")),
                    policy_id: None,
                    options: BTreeMap::new(),
                    mode: None,
                    ..Default::default()
                })
                .unwrap(),
            ),
        )
        .await;
    assert_eq!(brain_denied.status, 403, "{}", brain_denied.text);
    assert_eq!(
        brain_denied.read_as::<ErrorBody>().code.as_deref(),
        Some("space_compute_denied")
    );
    assert_eq!(
        app.call(
            Call::put(&paths::agent_brain("missing-agent"))
                .token(&session)
                .json(&json!({ "options": {} })),
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::put(&paths::agent_brain("main"))
                .token(&session)
                .json(&json!({ "policyId": "no-such-policy", "options": {} })),
        )
        .await
        .status,
        404
    );
    let brain_ok = app
        .call(
            Call::put(&paths::agent_brain("main")).token(&session).json(
                &serde_json::to_value(&AgentBrainWrite {
                    primary: Some(claude_target("build", "claude-a")),
                    policy_id: Some("p-cross".to_owned()),
                    options: BTreeMap::new(),
                    mode: None,
                    ..Default::default()
                })
                .unwrap(),
            ),
        )
        .await;
    assert_eq!(brain_ok.status, 200, "{}", brain_ok.text);
    assert_eq!(
        brain_ok
            .read_as::<AgentBrainView>()
            .primary
            .unwrap()
            .instance_id,
        "claude-a"
    );

    // Grant both `claude-a` and `acp-a` in Space 1, then test `POST /api/compute/preview` (`200`, `400`, `404`).
    assert_eq!(
        app.call(
            Call::put(&paths::space_compute(1)).token(&session).json(
                &serde_json::to_value(&SpaceComputeWrite {
                    grants: vec![
                        SpaceComputeGrantDto {
                            device: "build".to_owned(),
                            instance_id: "claude-a".to_owned(),
                        },
                        SpaceComputeGrantDto {
                            device: "build".to_owned(),
                            instance_id: "acp-a".to_owned(),
                        },
                    ],
                    default_chat_policy_id: Some("p-cross".to_owned()),
                    worker_policies,
                })
                .unwrap()
            ),
        )
        .await
        .status,
        200
    );

    let preview_ok = app
        .call(
            Call::post(paths::COMPUTE_PREVIEW).token(&session).json(
                &serde_json::to_value(&ComputePreviewRequest {
                    space_id: 1,
                    actor: ActorKindDto::TeamLead {
                        agent_id: "main".to_owned(),
                    },
                    policy_id: Some("p-cross".to_owned()),
                    current_target: None,
                    exclude_targets: Vec::new(),
                    prefer_low_cost: false,
                    swarm_demand: Some(SwarmDemandDto {
                        decomposable: true,
                        ultra_requested: false,
                        estimated_parts: 3,
                        estimated_tokens: 150_000,
                        requires_heterogeneous_profiles: false,
                    }),
                })
                .unwrap(),
            ),
        )
        .await;
    assert_eq!(preview_ok.status, 200, "{}", preview_ok.text);
    let preview_body: ComputePreviewResponse = preview_ok.read_as();
    assert_eq!(preview_body.selected.instance_id, "claude-a");
    assert!(preview_body.swarm.is_some());
    assert!(preview_body.directive.strict_directive);

    // Trigger quota hit on `claude-a` and preview cross-engine failover to `acp-a`.
    app.state
        .compute()
        .record_quota_hit(
            "build",
            "claude-a",
            &QuotaHit {
                kind: "rate_limit".to_owned(),
                retry_after_ms: Some(300_000),
                reset_at_ms: None,
                message: "5h limit reached".to_owned(),
            },
            900_000,
        )
        .await
        .unwrap();
    let preview_failover = app
        .call(
            Call::post(paths::COMPUTE_PREVIEW).token(&session).json(
                &serde_json::to_value(&ComputePreviewRequest {
                    space_id: 1,
                    actor: ActorKindDto::TaskWorker {
                        profile: WorkerProfileDto::Coding,
                        task_id: 1,
                    },
                    policy_id: Some("p-cross".to_owned()),
                    current_target: Some(("build".to_owned(), "claude-a".to_owned())),
                    exclude_targets: Vec::new(),
                    prefer_low_cost: false,
                    swarm_demand: None,
                })
                .unwrap(),
            ),
        )
        .await;
    assert_eq!(preview_failover.status, 200, "{}", preview_failover.text);
    let failover_body: ComputePreviewResponse = preview_failover.read_as();
    assert_eq!(failover_body.selected.instance_id, "acp-a");
    assert!(failover_body.requires_cross_engine_handoff);

    // `POST /api/compute/preview` -> `400` (`no_permitted_targets_in_space`) and `404` (unknown space).
    let preview_empty_space = app
        .call(
            Call::post(paths::COMPUTE_PREVIEW).token(&session).json(
                &serde_json::to_value(&ComputePreviewRequest {
                    space_id: space2.id.get(),
                    actor: ActorKindDto::TaskWorker {
                        profile: WorkerProfileDto::Coding,
                        task_id: 1,
                    },
                    policy_id: Some("p-cross".to_owned()),
                    current_target: None,
                    exclude_targets: Vec::new(),
                    prefer_low_cost: false,
                    swarm_demand: None,
                })
                .unwrap(),
            ),
        )
        .await;
    assert_eq!(
        preview_empty_space.status, 400,
        "{}",
        preview_empty_space.text
    );
    assert_eq!(
        preview_empty_space.read_as::<ErrorBody>().code.as_deref(),
        Some("no_permitted_targets_in_space")
    );
    assert_eq!(
        app.call(
            Call::post(paths::COMPUTE_PREVIEW).token(&session).json(
                &serde_json::to_value(&ComputePreviewRequest {
                    space_id: 999_999,
                    actor: ActorKindDto::TeamLead {
                        agent_id: "main".to_owned(),
                    },
                    policy_id: Some("p-cross".to_owned()),
                    current_target: None,
                    exclude_targets: Vec::new(),
                    prefer_low_cost: false,
                    swarm_demand: None,
                })
                .unwrap()
            ),
        )
        .await
        .status,
        404
    );

    // Unreference `p-cross` and assert `DELETE /api/compute/policies/p-cross` -> `204`.
    assert_eq!(
        app.call(
            Call::put(&paths::agent_brain("main"))
                .token(&session)
                .json(&json!({ "options": {} })),
        )
        .await
        .status,
        200
    );
    // Two-role fields: set work + options + toggles, verify partial PUT preserves them, and
    // verify explicit `"work": null` clears only `work`.
    let acp_work = sample_target(
        "build",
        "acp-a",
        DriverKindDto::Acp,
        "acp:acp-a",
        "gemini-neon",
        false,
    );
    let saved_roles = app
        .call(
            Call::put(&paths::agent_brain("main"))
                .token(&session)
                .json(&json!({
                    "options": { "effort": "medium" },
                    "work": acp_work,
                    "workOptions": { "effort": "high" },
                    "lowEffortEvents": true,
                    "strictProvider": true
                })),
        )
        .await;
    assert_eq!(saved_roles.status, 200, "{}", saved_roles.text);
    let view = saved_roles.read_as::<AgentBrainView>();
    assert_eq!(
        view.work.as_ref().map(|t| t.model.as_str()),
        Some("gemini-neon")
    );
    assert_eq!(
        view.work_options.get("effort").map(String::as_str),
        Some("high")
    );
    assert!(view.low_effort_events);
    assert!(view.strict_provider);

    let kept = app
        .call(
            Call::put(&paths::agent_brain("main"))
                .token(&session)
                .json(&json!({ "options": { "effort": "medium" } })),
        )
        .await;
    assert_eq!(kept.status, 200, "{}", kept.text);
    let kept_view = kept.read_as::<AgentBrainView>();
    assert_eq!(
        kept_view.work.as_ref().map(|t| t.model.as_str()),
        Some("gemini-neon")
    );
    assert_eq!(
        kept_view.work_options.get("effort").map(String::as_str),
        Some("high")
    );
    assert!(kept_view.low_effort_events);
    assert!(kept_view.strict_provider);

    let cleared = app
        .call(
            Call::put(&paths::agent_brain("main"))
                .token(&session)
                .json(&json!({ "options": {}, "work": null })),
        )
        .await;
    assert_eq!(cleared.status, 200, "{}", cleared.text);
    let cleared_view = cleared.read_as::<AgentBrainView>();
    assert!(cleared_view.work.is_none());
    assert!(cleared_view.low_effort_events);
    assert!(cleared_view.strict_provider);

    assert_eq!(
        app.call(
            Call::put(&paths::space_compute(1))
                .token(&session)
                .json(&json!({ "grants": [], "workerPolicies": {} })),
        )
        .await
        .status,
        200
    );
    // An ungranted `work` target is rejected with 403 `space_compute_denied`.
    let denied_work = app
        .call(
            Call::put(&paths::agent_brain("main"))
                .token(&session)
                .json(&json!({ "options": {}, "work": acp_work })),
        )
        .await;
    assert_eq!(denied_work.status, 403, "{}", denied_work.text);
    assert_eq!(
        denied_work.read_as::<ErrorBody>().code.as_deref(),
        Some("space_compute_denied")
    );
    assert_eq!(
        app.call(Call::delete(&paths::compute_policy("p-cross")).token(&session))
            .await
            .status,
        204
    );
}

#[tokio::test]
pub(crate) async fn mcp_runner_and_hut_enforce_gate_statuses() {
    use opensecond_core::agents::AgentId;
    use opensecond_core::execution::{
        EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
    };
    use opensecond_core::task::ThreadAssignee;
    use opensecond_db::NewBoundedThread;

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });

    assert_eq!(
        app.call(Call::post(paths::AGENTS).token(&session).json(&json!({
            "id": "gate-bot",
            "name": "Gate Bot",
            "principal": "owner",
            "createDmRoom": false
        })))
        .await
        .status,
        200
    );
    let agent_id = AgentId::parse("gate-bot").unwrap();
    let thread_room = db
        .rooms()
        .create_bounded_thread(
            NewBoundedThread {
                parent: opensecond_core::RoomId::MAIN,
                anchor: None,
                name: "Gate status check".to_owned(),
                assignee: ThreadAssignee::Agent(agent_id.clone()),
                root_thread_id: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap()
        .id;
    let sid = "r-deadbeef00112233";

    let runner_tok = app
        .state
        .execution_tokens()
        .issue(
            ExecutionIdentity {
                actor_agent_id: agent_id.clone(),
                space_id: SpaceId::PERSONAL,
                scope_id: thread_room,
                thread_id: Some(thread_room),
                run_id: None,
                session_id: Some(sid.to_owned()),
                runtime_kind: RuntimeKind::CodingRunner,
                policy: ExecutionPolicy::Coding,
                lane: ExecutionLaneKey::ThreadWork {
                    thread_id: thread_room,
                    agent_id: agent_id.clone(),
                },
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Runner,
            None,
            Some("box".to_owned()),
            None,
        )
        .await
        .unwrap();
    let hut_tok = app
        .state
        .execution_tokens()
        .issue_in_memory(
            ExecutionIdentity {
                actor_agent_id: agent_id.clone(),
                space_id: SpaceId::PERSONAL,
                scope_id: thread_room,
                thread_id: Some(thread_room),
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::ChatTurn,
                policy: ExecutionPolicy::Interactive,
                lane: ExecutionLaneKey::ThreadWork {
                    thread_id: thread_room,
                    agent_id: agent_id.clone(),
                },
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Hut,
            None,
            Some("box".to_owned()),
        )
        .unwrap();

    // /mcp/runner 403 on missing session header.
    assert_eq!(
        app.call(
            Call::post(paths::MCP_RUNNER)
                .header("authorization", &format!("Bearer {}", runner_tok.as_str()))
                .json(&ping),
        )
        .await
        .status,
        403
    );

    // Disable agent -> 403 on /mcp/hut.
    let mut agent = db.agents().get(&agent_id).await.unwrap().unwrap();
    agent.enabled = false;
    db.agents().update(&agent, app.clock_now()).await.unwrap();
    assert_eq!(
        app.call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &format!("Bearer {}", hut_tok.as_str()))
                .json(&ping),
        )
        .await
        .status,
        403
    );

    // Re-enable agent and bump DB fence -> 409 on /mcp/runner and /mcp/hut.
    agent.enabled = true;
    db.agents().update(&agent, app.clock_now()).await.unwrap();
    db.rooms().bump_fence_token(thread_room).await.unwrap();
    assert_eq!(
        app.call(
            Call::post(paths::MCP_RUNNER)
                .header("authorization", &format!("Bearer {}", runner_tok.as_str()))
                .header("x-opensecond-session", sid)
                .header("x-opensecond-thread", &thread_room.get().to_string())
                .json(&ping),
        )
        .await
        .status,
        409
    );
    assert_eq!(
        app.call(
            Call::post(paths::MCP_HUT)
                .header("authorization", &format!("Bearer {}", hut_tok.as_str()))
                .json(&ping),
        )
        .await
        .status,
        409
    );
}
