use std::collections::BTreeMap;

use garde::Validate as _;
use opensecond_api::compute::{
    ActorKindDto, AgentBrainView, AgentBrainWrite, ComputeDirectiveDto, ComputePolicyWrite,
    ComputeTargetDto, CostClassDto, DriverKindDto, PolicyTierDto, SpaceComputeGrantDto,
    SpaceComputeView, SpaceComputeWrite, SwarmModeDto, WorkerProfileDto,
};
use opensecond_api::error::ErrorBody;
use opensecond_api::pools::ContinuationOutcome;
use opensecond_api::runner::actions::SendToSession;
use opensecond_api::runner::new_session::OpenSession;
use serde_json::json;

#[test]
fn compute_directive_parses_adr_wire_example_and_round_trips() {
    let raw = json!({
        "directiveId": "dir-01j9k8",
        "spaceId": 2,
        "actor": { "kind": "task_worker", "profile": "coding", "taskId": 412 },
        "target": {
            "device": "workstation",
            "instanceId": "acp",
            "driver": "acp",
            "continuationFamily": "acp-gemini",
            "model": "gemini-pro-orchestrator-neon",
            "options": { "thinking": "high" }
        },
        "fenceToken": 7,
        "swarmBudget": {
            "mode": "macro_dag",
            "maxParallelLanes": 3,
            "perLaneTokenBudget": 400_000,
            "requiresOwnerApproval": false
        },
        "handoff": {
            "worktreePath": "/var/work/t-412",
            "branch": "task/412-compute-cutover",
            "userTurnEnvelope": "[Handoff]\nPrevious engine hit five_hour limit..."
        },
        "strictDirective": true
    });

    let directive: ComputeDirectiveDto = serde_json::from_value(raw).unwrap();
    assert_eq!(directive.directive_id, "dir-01j9k8");
    assert_eq!(directive.space_id, 2);
    assert_eq!(
        directive.actor,
        ActorKindDto::TaskWorker {
            profile: WorkerProfileDto::Coding,
            task_id: 412,
        }
    );
    assert_eq!(directive.target.driver, DriverKindDto::Acp);
    assert_eq!(directive.target.cost_class, CostClassDto::IncludedQuota);
    assert!(directive.target.supports_guarded_gate);
    assert!(directive.strict_directive);
    let budget = directive.swarm_budget.as_ref().unwrap();
    assert_eq!(budget.max_parallel(), 3);
    assert_eq!(budget.total_token_budget(100), 1_200_000);
    assert!(matches!(budget.mode, SwarmModeDto::MacroDag { .. }));

    let encoded = serde_json::to_value(&directive).unwrap();
    let round_trip: ComputeDirectiveDto = serde_json::from_value(encoded).unwrap();
    assert_eq!(round_trip, directive);
}

#[test]
fn compute_request_validation_and_runner_wire_envelopes() {
    let invalid_policy = ComputePolicyWrite {
        id: None,
        label: "  ".to_owned(),
        tiers: Vec::new(),
        max_cooldown_ms: Some(10),
        allow_cross_provider_handoff: true,
    };
    assert!(invalid_policy.validate().is_err());

    let valid_target = ComputeTargetDto {
        device: "workstation".to_owned(),
        instance_id: "oc-local".to_owned(),
        driver: DriverKindDto::OpenCode,
        continuation_family: "opencode:local".to_owned(),
        model: "qwen3-coder".to_owned(),
        options: BTreeMap::new(),
        cost_class: CostClassDto::LocalFree,
        supports_native_swarm: false,
        supports_guarded_gate: true,
    };
    let valid_policy = ComputePolicyWrite {
        id: Some("coding-default".to_owned()),
        label: "Coding Default".to_owned(),
        tiers: vec![PolicyTierDto {
            priority: 0,
            target: valid_target.clone(),
            opt_in_only: false,
        }],
        max_cooldown_ms: Some(3_600_000),
        allow_cross_provider_handoff: true,
    };
    assert!(valid_policy.validate().is_ok());

    let brain = AgentBrainWrite {
        primary: Some(valid_target.clone()),
        policy_id: Some("coding-default".to_owned()),
        options: BTreeMap::new(),
        work: Some(Some(valid_target)),
        work_options: Some(BTreeMap::from([("effort".to_owned(), "high".to_owned())])),
        low_effort_events: Some(true),
        strict_provider: Some(true),
        preferred_accounts: None,
        mode: None,
    };
    assert!(brain.validate().is_ok());

    let legacy_view: AgentBrainView = serde_json::from_value(json!({
        "agentId": "main",
        "options": { "effort": "medium" }
    }))
    .unwrap();
    assert!(legacy_view.work.is_none());
    assert!(legacy_view.work_options.is_empty());
    assert!(!legacy_view.low_effort_events);
    assert!(!legacy_view.strict_provider);

    let omitted_write: AgentBrainWrite = serde_json::from_value(json!({})).unwrap();
    assert!(omitted_write.work.is_none());
    assert!(omitted_write.work_options.is_none());
    assert!(omitted_write.low_effort_events.is_none());
    assert!(omitted_write.strict_provider.is_none());

    let clear_work: AgentBrainWrite = serde_json::from_value(json!({
        "work": null,
        "lowEffortEvents": true,
        "strictProvider": true
    }))
    .unwrap();
    assert_eq!(clear_work.work, Some(None));
    assert_eq!(clear_work.low_effort_events, Some(true));
    assert_eq!(clear_work.strict_provider, Some(true));

    let space_write = SpaceComputeWrite {
        grants: vec![SpaceComputeGrantDto {
            device: "workstation".to_owned(),
            instance_id: "oc-local".to_owned(),
        }],
        default_chat_policy_id: Some("coding-default".to_owned()),
        worker_policies: BTreeMap::from([(WorkerProfileDto::Coding, "coding-default".to_owned())]),
    };
    assert!(space_write.validate().is_ok());

    let err = ErrorBody::with_code("stale worker fence", "stale_fence");
    let err_json = serde_json::to_value(&err).unwrap();
    assert_eq!(err_json["code"], "stale_fence");
    assert_eq!(
        ContinuationOutcome::CrossEngineHandoff.as_str(),
        "cross_engine_handoff"
    );

    let open: OpenSession = serde_json::from_value(json!({
        "machine": "workstation",
        "cwd": "/work/repo",
        "text": "Run",
        "computeDirective": null
    }))
    .unwrap();
    assert!(open.compute_directive.is_none());

    let send: SendToSession = serde_json::from_value(json!({
        "text": "Continue",
        "computeDirective": null
    }))
    .unwrap();
    assert!(send.compute_directive.is_none());
}

#[test]
fn space_compute_view_always_serializes_effective_grants() {
    let empty_grants_view = SpaceComputeView {
        space_id: 2,
        grants: Vec::new(),
        effective_grants: Vec::new(),
        explicit_grants: true,
        default_chat_policy_id: None,
        worker_policies: BTreeMap::new(),
        updated_at: None,
    };
    let encoded_view = serde_json::to_value(&empty_grants_view).unwrap();
    assert_eq!(encoded_view.get("effectiveGrants"), Some(&json!([])));

    let legacy_space_view: SpaceComputeView = serde_json::from_value(json!({
        "spaceId": 1,
        "explicitGrants": false
    }))
    .unwrap();
    assert_eq!(legacy_space_view.effective_grants, []);
}
