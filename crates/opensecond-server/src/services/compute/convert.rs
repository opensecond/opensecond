//! Bidirectional conversions between [`opensecond_core::compute`] domain types and
//! [`opensecond_api::compute`] wire DTOs.

use std::collections::BTreeMap;

use opensecond_api::compute::{
    ActorKindDto, AgentBrainView, AgentBrainWrite, AgentPreferredAccountDto, ComputeDirectiveDto,
    ComputePolicyView, ComputePolicyWrite, ComputeTargetDto, CostClassDto, DowngradeReasonDto,
    DriverKindDto, HandoffPayloadDto, PolicyTierDto, QuotaHitDto, SpaceComputeGrantDto,
    SpaceComputeView, SwarmBudgetDto, SwarmDecisionDto, SwarmDemandDto, SwarmModeDto,
    WorkerProfileDto,
};
use opensecond_api::providers::AccessMode;
use opensecond_core::SpaceId;
use opensecond_core::compute::{
    ActorKind, AgentBrain, AgentPreferredAccount, ComputeDirective, ComputePolicy, ComputeTarget,
    CostClass, DEFAULT_MAX_COOLDOWN_MS, DowngradeReason, DriverKind, HandoffDirective, PolicyTier,
    QuotaHit, SpaceComputeConfig, SpaceComputeGrant, SwarmBudget, SwarmDecision, SwarmDemand,
    SwarmMode, WorkerProfile,
};
use opensecond_core::providers::RuntimeMode;
use opensecond_db::StoredComputePolicy;

use crate::convert::timestamp_to_api;

use super::ComputeError;

pub(crate) const fn driver_to_api(driver: DriverKind) -> DriverKindDto {
    match driver {
        DriverKind::Claude => DriverKindDto::Claude,
        DriverKind::Acp => DriverKindDto::Acp,
        DriverKind::Codex => DriverKindDto::Codex,
        DriverKind::OpenCode => DriverKindDto::OpenCode,
        DriverKind::Http => DriverKindDto::Http,
    }
}

pub(crate) const fn driver_from_api(driver: DriverKindDto) -> DriverKind {
    match driver {
        DriverKindDto::Claude => DriverKind::Claude,
        DriverKindDto::Acp => DriverKind::Acp,
        DriverKindDto::Codex => DriverKind::Codex,
        DriverKindDto::OpenCode => DriverKind::OpenCode,
        DriverKindDto::Http => DriverKind::Http,
    }
}

pub(crate) const fn cost_to_api(cost: CostClass) -> CostClassDto {
    match cost {
        CostClass::IncludedQuota => CostClassDto::IncludedQuota,
        CostClass::MeteredApi => CostClassDto::MeteredApi,
        CostClass::LocalFree => CostClassDto::LocalFree,
    }
}

pub(crate) const fn cost_from_api(cost: CostClassDto) -> CostClass {
    match cost {
        CostClassDto::IncludedQuota => CostClass::IncludedQuota,
        CostClassDto::MeteredApi => CostClass::MeteredApi,
        CostClassDto::LocalFree => CostClass::LocalFree,
    }
}

pub(crate) const fn profile_to_api(profile: WorkerProfile) -> WorkerProfileDto {
    match profile {
        WorkerProfile::Coding => WorkerProfileDto::Coding,
        WorkerProfile::Analysis => WorkerProfileDto::Analysis,
        WorkerProfile::Research => WorkerProfileDto::Research,
        WorkerProfile::Ops => WorkerProfileDto::Ops,
    }
}

pub(crate) const fn profile_from_api(profile: WorkerProfileDto) -> WorkerProfile {
    match profile {
        WorkerProfileDto::Coding => WorkerProfile::Coding,
        WorkerProfileDto::Analysis => WorkerProfile::Analysis,
        WorkerProfileDto::Research => WorkerProfile::Research,
        WorkerProfileDto::Ops => WorkerProfile::Ops,
    }
}

pub(crate) fn mode_to_api(mode: RuntimeMode) -> AccessMode {
    AccessMode::from(mode.word())
}

pub(crate) fn mode_from_api(mode: &AccessMode) -> Result<RuntimeMode, ComputeError> {
    RuntimeMode::parse(mode.as_str())
        .ok_or_else(|| ComputeError::Invalid(format!("unknown access mode `{}`", mode.as_str())))
}

pub(crate) fn target_to_api(target: &ComputeTarget) -> ComputeTargetDto {
    ComputeTargetDto {
        device: target.device.clone(),
        instance_id: target.instance_id.clone(),
        driver: driver_to_api(target.driver),
        continuation_family: target.continuation_family.clone(),
        model: target.model.clone(),
        options: target.options.clone(),
        cost_class: cost_to_api(target.cost_class),
        supports_native_swarm: target.supports_native_swarm,
        supports_guarded_gate: target.supports_guarded_gate,
    }
}

pub(crate) fn target_from_api(dto: &ComputeTargetDto) -> ComputeTarget {
    ComputeTarget {
        device: dto.device.trim().to_owned(),
        instance_id: dto.instance_id.trim().to_owned(),
        driver: driver_from_api(dto.driver),
        continuation_family: dto.continuation_family.trim().to_owned(),
        model: dto.model.trim().to_owned(),
        options: dto.options.clone(),
        cost_class: cost_from_api(dto.cost_class),
        supports_native_swarm: dto.supports_native_swarm,
        supports_guarded_gate: dto.supports_guarded_gate,
    }
}

pub(crate) fn policy_to_api(stored: &StoredComputePolicy) -> ComputePolicyView {
    ComputePolicyView {
        id: stored.policy.id.clone(),
        label: stored.policy.label.clone(),
        tiers: stored
            .policy
            .tiers
            .iter()
            .map(|tier| PolicyTierDto {
                priority: tier.priority,
                target: target_to_api(&tier.target),
                opt_in_only: tier.opt_in_only,
            })
            .collect(),
        max_cooldown_ms: stored.policy.max_cooldown_ms,
        allow_cross_provider_handoff: stored.policy.allow_cross_provider_handoff,
        created_at: timestamp_to_api(stored.created_at),
        updated_at: timestamp_to_api(stored.updated_at),
    }
}

pub(crate) fn policy_from_write(id: String, write: &ComputePolicyWrite) -> ComputePolicy {
    ComputePolicy {
        id,
        label: write.label.trim().to_owned(),
        tiers: write
            .tiers
            .iter()
            .map(|tier| PolicyTier {
                priority: tier.priority,
                target: target_from_api(&tier.target),
                opt_in_only: tier.opt_in_only,
            })
            .collect(),
        max_cooldown_ms: write.max_cooldown_ms.unwrap_or(DEFAULT_MAX_COOLDOWN_MS),
        allow_cross_provider_handoff: write.allow_cross_provider_handoff,
    }
}

pub(crate) fn space_config_to_api(
    space_id: SpaceId,
    config: Option<&SpaceComputeConfig>,
    grants: &[SpaceComputeGrant],
    effective_grants: &[SpaceComputeGrant],
) -> SpaceComputeView {
    let worker_policies: BTreeMap<WorkerProfileDto, String> = config.map_or_default(|cfg| {
        cfg.worker_policies
            .iter()
            .map(|(profile, policy_id)| (profile_to_api(*profile), policy_id.clone()))
            .collect()
    });
    let updated_at = config
        .and_then(|cfg| cfg.updated_at)
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map(timestamp_to_api);
    let to_dto = |grant: &SpaceComputeGrant| SpaceComputeGrantDto {
        device: grant.device.clone(),
        instance_id: grant.instance_id.clone(),
    };
    SpaceComputeView {
        space_id: space_id.get(),
        grants: grants.iter().map(to_dto).collect(),
        effective_grants: effective_grants.iter().map(to_dto).collect(),
        explicit_grants: config.is_some_and(|cfg| cfg.explicit_grants),
        default_chat_policy_id: config.and_then(|cfg| cfg.default_chat_policy_id.clone()),
        worker_policies,
        updated_at,
    }
}

pub(crate) fn preferred_account_to_api(pref: &AgentPreferredAccount) -> AgentPreferredAccountDto {
    AgentPreferredAccountDto {
        space_id: pref.space_id.get(),
        driver: driver_to_api(pref.driver),
        device: pref.device.clone(),
        instance_id: pref.instance_id.clone(),
    }
}

pub(crate) fn preferred_account_from_api(dto: &AgentPreferredAccountDto) -> AgentPreferredAccount {
    let clean = |opt: &Option<String>| {
        opt.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    AgentPreferredAccount {
        space_id: SpaceId::new(dto.space_id),
        driver: driver_from_api(dto.driver),
        device: clean(&dto.device),
        instance_id: clean(&dto.instance_id),
    }
}

pub(crate) fn brain_to_api(agent_id: &str, brain: Option<&AgentBrain>) -> AgentBrainView {
    let updated_at = brain
        .and_then(|b| b.updated_at)
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map(timestamp_to_api);
    AgentBrainView {
        agent_id: agent_id.to_owned(),
        primary: brain.and_then(|b| b.primary.as_ref()).map(target_to_api),
        policy_id: brain.and_then(|b| b.policy_id.clone()),
        options: brain.map_or_default(|b| b.options.clone()),
        work: brain.and_then(|b| b.work.as_ref()).map(target_to_api),
        work_options: brain.map_or_default(|b| b.work_options.clone()),
        low_effort_events: brain.is_some_and(|b| b.low_effort_events),
        strict_provider: brain.is_some_and(|b| b.strict_provider),
        preferred_accounts: brain.map_or_default(|b| {
            b.preferred_accounts
                .iter()
                .map(preferred_account_to_api)
                .collect()
        }),
        mode: brain.and_then(|b| b.mode).map(mode_to_api),
        updated_at,
    }
}

/// `write` for `agent_id`, with the work role, preferred accounts, and event effort it leaves out as `saved`.
pub(crate) fn brain_from_write(
    agent_id: &str,
    write: &AgentBrainWrite,
    saved: Option<&AgentBrain>,
) -> Result<AgentBrain, ComputeError> {
    let mode = write.mode.as_ref().map(mode_from_api).transpose()?;
    Ok(AgentBrain {
        agent_id: agent_id.to_owned(),
        primary: write.primary.as_ref().map(target_from_api),
        policy_id: write
            .policy_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        options: write.options.clone(),
        work: match &write.work {
            Some(work) => work.as_ref().map(target_from_api),
            None => saved.and_then(|b| b.work.clone()),
        },
        work_options: write
            .work_options
            .clone()
            .unwrap_or_else(|| saved.map_or_default(|b| b.work_options.clone())),
        low_effort_events: write
            .low_effort_events
            .unwrap_or_else(|| saved.is_some_and(|b| b.low_effort_events)),
        strict_provider: write
            .strict_provider
            .unwrap_or_else(|| saved.is_some_and(|b| b.strict_provider)),
        preferred_accounts: match &write.preferred_accounts {
            Some(list) => list.iter().map(preferred_account_from_api).collect(),
            None => saved.map_or_default(|b| b.preferred_accounts.clone()),
        },
        mode,
        updated_at: None,
    })
}

pub(crate) fn actor_from_api(dto: &ActorKindDto) -> ActorKind {
    match dto {
        ActorKindDto::TeamLead { agent_id } => ActorKind::TeamLead {
            agent_id: agent_id.trim().to_owned(),
        },
        ActorKindDto::TaskWorker { profile, task_id } => ActorKind::TaskWorker {
            profile: profile_from_api(*profile),
            task_id: *task_id,
        },
    }
}

pub(crate) fn actor_to_api(actor: &ActorKind) -> ActorKindDto {
    match actor {
        ActorKind::TeamLead { agent_id } => ActorKindDto::TeamLead {
            agent_id: agent_id.clone(),
        },
        ActorKind::TaskWorker { profile, task_id } => ActorKindDto::TaskWorker {
            profile: profile_to_api(*profile),
            task_id: *task_id,
        },
    }
}

pub(crate) fn swarm_demand_from_api(dto: &SwarmDemandDto) -> SwarmDemand {
    SwarmDemand {
        decomposable: dto.decomposable,
        ultra_requested: dto.ultra_requested,
        estimated_parts: dto.estimated_parts,
        estimated_tokens: dto.estimated_tokens,
        requires_heterogeneous_profiles: dto.requires_heterogeneous_profiles,
    }
}

const fn downgrade_to_api(reason: DowngradeReason) -> DowngradeReasonDto {
    match reason {
        DowngradeReason::NotDecomposable => DowngradeReasonDto::NotDecomposable,
        DowngradeReason::LowQuotaHeadroom => DowngradeReasonDto::LowQuotaHeadroom,
        DowngradeReason::ConcurrencySaturated => DowngradeReasonDto::ConcurrencySaturated,
        DowngradeReason::NativeSwarmUnsupported => DowngradeReasonDto::NativeSwarmUnsupported,
    }
}

pub(crate) fn swarm_mode_to_api(
    mode: &SwarmMode,
    single_token_budget: Option<u64>,
) -> SwarmModeDto {
    match mode {
        SwarmMode::Single { downgrade_reason } => SwarmModeDto::Single {
            downgrade_reason: downgrade_reason.map(downgrade_to_api),
            token_budget: single_token_budget,
        },
        SwarmMode::NativeSwarm {
            max_parallel,
            token_budget,
            allow_subagent_model_downgrade,
        } => SwarmModeDto::NativeSwarm {
            max_parallel: *max_parallel,
            token_budget: *token_budget,
            allow_subagent_model_downgrade: *allow_subagent_model_downgrade,
        },
        SwarmMode::MacroDag {
            max_parallel_lanes,
            per_lane_token_budget,
            allow_cross_provider_lanes,
        } => SwarmModeDto::MacroDag {
            max_parallel_lanes: *max_parallel_lanes,
            per_lane_token_budget: *per_lane_token_budget,
            allow_cross_provider_lanes: *allow_cross_provider_lanes,
        },
    }
}

pub(crate) fn swarm_decision_to_api(
    decision: &SwarmDecision,
    single_token_budget: Option<u64>,
) -> SwarmDecisionDto {
    SwarmDecisionDto {
        mode: swarm_mode_to_api(&decision.mode, single_token_budget),
        requires_owner_approval: decision.requires_owner_approval,
        reason: decision.reason.clone(),
    }
}

pub(crate) fn swarm_budget_to_api(budget: &SwarmBudget) -> SwarmBudgetDto {
    let single_budget =
        matches!(budget.mode, SwarmMode::Single { .. }).then_some(budget.token_budget);
    SwarmBudgetDto {
        mode: swarm_mode_to_api(&budget.mode, single_budget),
        requires_owner_approval: budget.requires_owner_approval,
    }
}

pub(crate) fn handoff_to_api(handoff: &HandoffDirective) -> HandoffPayloadDto {
    HandoffPayloadDto {
        worktree_path: handoff.worktree_path.clone(),
        branch: handoff.branch.clone(),
        user_turn_envelope: handoff.user_turn_envelope.clone(),
        from_target: Some(handoff.from_target.clone()),
        to_target: Some(handoff.to_target.clone()),
    }
}

pub(crate) fn directive_to_api(
    directive: &ComputeDirective,
    handoff: Option<&HandoffDirective>,
) -> ComputeDirectiveDto {
    ComputeDirectiveDto {
        directive_id: directive.directive_id.clone(),
        space_id: directive.space_id,
        actor: actor_to_api(&directive.actor),
        target: target_to_api(&directive.target),
        fence_token: directive.fence_token,
        swarm_budget: directive.swarm_budget.as_ref().map(swarm_budget_to_api),
        handoff: handoff.map(handoff_to_api),
        strict_directive: directive.strict_directive,
    }
}

pub(crate) fn quota_hit_from_api(dto: &QuotaHitDto) -> QuotaHit {
    QuotaHit {
        kind: dto.kind.clone(),
        retry_after_ms: dto.retry_after_ms,
        reset_at_ms: dto.reset_at_ms,
        message: dto.message.clone(),
    }
}
