//! `/api/compute/*`, `/api/spaces/{id}/compute`, `/api/agents/{id}/brain`, and runner
//! [`ComputeDirectiveDto`] wire types (ADR 0047).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::providers::AccessMode;
use crate::serde_util::is_false;
use crate::time::Timestamp;

const fn yes() -> bool {
    true
}

const fn default_included_quota() -> CostClassDto {
    CostClassDto::IncludedQuota
}

/// Workload profile for stateless Task Workers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum WorkerProfileDto {
    /// Code edits, git worktrees, tests, builds, refactors.
    Coding,
    /// Log inspection, metrics, document synthesis, structured critique.
    Analysis,
    /// Literature and codebase exploration, web research, competitive discovery.
    Research,
    /// Deployments, provisioners, releases, diagnostics, gated maintenance.
    Ops,
}

/// Execution engine driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum DriverKindDto {
    /// Anthropic Claude CLI or native Claude driver.
    Claude,
    /// Agent Client Protocol driver.
    Acp,
    /// `OpenAI` Codex driver.
    Codex,
    /// `OpenCode` harness driver.
    #[serde(rename = "opencode", alias = "open_code")]
    OpenCode,
    /// Direct HTTP model endpoint driver.
    Http,
}

/// Billing and quota classification for a compute target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CostClassDto {
    /// Subscription or included rolling quota window.
    IncludedQuota,
    /// Pay-as-you-go metered API billing.
    MeteredApi,
    /// Local self-hosted model with zero per-token API charge.
    LocalFree,
}

/// Reason a requested parallel execution downgraded to single-worker topology.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum DowngradeReasonDto {
    /// The task is not decomposable or has only one part.
    NotDecomposable,
    /// Pool quota headroom cannot safely sustain multi-agent fan-out.
    LowQuotaHeadroom,
    /// Concurrency caps or active sessions leave fewer than two slots.
    ConcurrencySaturated,
    /// Primary target lacks native swarm support and `MacroDag` criteria are not met.
    NativeSwarmUnsupported,
}

/// A concrete routable runtime target (`device` + `instanceId` + `model`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ComputeTargetDto {
    /// Machine or runner device name (`"server"` or runner name).
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(min = 1, max = 128))
    )]
    pub device: String,
    /// Provider account or instance identifier on `device`.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(min = 1, max = 64))
    )]
    pub instance_id: String,
    /// Engine driver used to run turns on this target.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub driver: DriverKindDto,
    /// Shared continuation family key (`"claude"`, `"codex:..."`, `"opencode:..."`, `"acp:..."`).
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(min = 1, max = 256))
    )]
    pub continuation_family: String,
    /// Model identifier passed to the driver.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(min = 1, max = 160))
    )]
    pub model: String,
    /// Driver-specific key/value options (`effort`, `thinking`, ...).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub options: BTreeMap<String, String>,
    /// Billing class used for cost-aware scoring.
    #[serde(default = "default_included_quota")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub cost_class: CostClassDto,
    /// Whether this target supports native subagent swarming inside one run.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub supports_native_swarm: bool,
    /// Whether this target enforces guarded worker tool gates.
    #[serde(default = "yes")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub supports_guarded_gate: bool,
}

/// One ranked tier inside a compute policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct PolicyTierDto {
    /// Lower numbers represent higher preference (`0` is primary).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub priority: u16,
    /// Concrete compute target configuration for this tier.
    #[cfg_attr(feature = "validate", garde(dive))]
    pub target: ComputeTargetDto,
    /// If `true`, skip unless already pinned as the active target.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub opt_in_only: bool,
}

/// Ordered cross-provider fallback policy returned by `/api/compute/policies`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ComputePolicyView {
    /// Stable policy identifier.
    pub id: String,
    /// Human-readable policy label.
    pub label: String,
    /// Ordered priority tiers spanning one or more drivers.
    pub tiers: Vec<PolicyTierDto>,
    /// Maximum cooldown backoff ceiling in milliseconds.
    pub max_cooldown_ms: i64,
    /// Whether a session may fall back across incompatible `continuationFamily` drivers.
    pub allow_cross_provider_handoff: bool,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Last update timestamp.
    pub updated_at: Timestamp,
}

/// Request body for `POST /api/compute/policies` and `PUT /api/compute/policies/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ComputePolicyWrite {
    /// Policy id (`POST` derives one from `label` when omitted; `PUT` uses the path id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 64))))]
    pub id: Option<String>,
    /// Human-readable policy label (1 to 60 characters).
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(chars, min = 1, max = 60))
    )]
    pub label: String,
    /// Ordered priority tiers (at least 1 tier, up to 32).
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 32), dive))]
    pub tiers: Vec<PolicyTierDto>,
    /// Maximum cooldown backoff ceiling in milliseconds (`1_000..=86_400_000`, default `3_600_000`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 1_000, max = 86_400_000)))]
    pub max_cooldown_ms: Option<i64>,
    /// Whether a session may fall back across incompatible `continuationFamily` drivers.
    #[serde(default = "yes")]
    #[cfg_attr(feature = "validate", garde(skip))]
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub allow_cross_provider_handoff: bool,
}

/// `GET /api/compute/policies`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ComputePoliciesPage {
    /// Configured compute policies.
    pub policies: Vec<ComputePolicyView>,
}

/// Explicit Space compute grant allowing a Space to spend quota on `(device, instanceId)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct SpaceComputeGrantDto {
    /// Permitted runner or server device name.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(min = 1, max = 128))
    )]
    pub device: String,
    /// Permitted provider instance identifier on `device`.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(min = 1, max = 64))
    )]
    pub instance_id: String,
}

/// `GET /api/spaces/{id}/compute` and `PUT /api/spaces/{id}/compute` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SpaceComputeView {
    /// Space identifier.
    pub space_id: i64,
    /// Explicit compute grants permitted for this Space.
    #[serde(default)]
    pub grants: Vec<SpaceComputeGrantDto>,
    /// Server-authoritative effective grants permitted for this Space (explicit grants plus
    /// default Space bindings when `explicitGrants` is `false`).
    #[serde(default)]
    pub effective_grants: Vec<SpaceComputeGrantDto>,
    /// Whether grants for this Space are explicitly governed.
    pub explicit_grants: bool,
    /// Default fallback policy id for persistent Team Leads in this Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_chat_policy_id: Option<String>,
    /// Mapping from stateless worker profile to compute policy id.
    #[serde(default)]
    pub worker_policies: BTreeMap<WorkerProfileDto, String>,
    /// Timestamp when Space compute settings last changed, if saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<Timestamp>,
}

/// `PUT /api/spaces/{id}/compute` request body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct SpaceComputeWrite {
    /// Explicit compute grants for this Space (no wildcards).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(length(max = 128), dive))]
    pub grants: Vec<SpaceComputeGrantDto>,
    /// Default fallback policy id for persistent Team Leads in this Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 64))))]
    pub default_chat_policy_id: Option<String>,
    /// Mapping from stateless worker profile to compute policy id.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub worker_policies: BTreeMap<WorkerProfileDto, String>,
}

/// Per-Space preferred provider account for an agent.
///
/// Leaving both `device` and `instanceId` unset explicitly picks Automatic balancing across
/// permitted accounts of `driver` in `spaceId`. Setting both prefers that account first, failing
/// over within `spaceId` while unavailable and returning to it once it recovers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AgentPreferredAccountDto {
    /// Space identifier this preference applies to.
    #[cfg_attr(feature = "validate", garde(range(min = 1)))]
    pub space_id: i64,
    /// Engine driver (`claude`, `acp`, `codex`, `opencode`, `http`).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub driver: DriverKindDto,
    /// Preferred device (`"server"` or runner name); omit or set `null` for Automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(inner(custom(crate::rules::not_blank), length(min = 1, max = 128)))
    )]
    pub device: Option<String>,
    /// Preferred account/instance identifier on `device`; omit or set `null` for Automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(inner(custom(crate::rules::not_blank), length(min = 1, max = 64)))
    )]
    pub instance_id: Option<String>,
}

/// `GET /api/agents/{id}/brain` and `PUT /api/agents/{id}/brain` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentBrainView {
    /// Agent identifier (`"main"`, etc.).
    pub agent_id: String,
    /// Optional explicit primary compute target of this agent's own turns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary: Option<ComputeTargetDto>,
    /// Optional fallback policy id evaluated after or instead of `primary`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_id: Option<String>,
    /// Driver-specific default options (`effort`, `thinking`, ...).
    #[serde(default)]
    pub options: BTreeMap<String, String>,
    /// Optional target of the threads and task runs this agent starts; left out, the Space's
    /// worker policy picks one for each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<ComputeTargetDto>,
    /// Driver-specific default options of `work`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub work_options: BTreeMap<String, String>,
    /// Whether a turn the server's own event started runs at low effort, when the model takes one.
    #[serde(default)]
    pub low_effort_events: bool,
    /// Whether this agent stays locked to its configured provider and never falls back to another driver.
    #[serde(default)]
    pub strict_provider: bool,
    /// Per-Space preferred accounts for this agent (one entry per `(spaceId, driver)`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preferred_accounts: Vec<AgentPreferredAccountDto>,
    /// Optional runtime access mode requested for this Team Lead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<AccessMode>,
    /// Timestamp when this Brain last changed, if saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<Timestamp>,
}

/// `PUT /api/agents/{id}/brain` request body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AgentBrainWrite {
    /// Optional explicit primary compute target bound to this Team Lead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub primary: Option<ComputeTargetDto>,
    /// Optional fallback policy id evaluated after or instead of `primary`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 64))))]
    pub policy_id: Option<String>,
    /// Driver-specific default options (`effort`, `thinking`, ...).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub options: BTreeMap<String, String>,
    /// Target of the threads and task runs this agent starts: `null` leaves each to the Space's
    /// worker policy, left out keeps what is saved.
    #[serde(
        default,
        deserialize_with = "crate::serde_util::null_as_some",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<ComputeTargetDto>))]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub work: Option<Option<ComputeTargetDto>>,
    /// Driver-specific default options of `work`; left out keeps what is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub work_options: Option<BTreeMap<String, String>>,
    /// Whether a turn the server's own event started runs at low effort; left out keeps what is
    /// saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub low_effort_events: Option<bool>,
    /// Whether this agent stays locked to its configured provider; left out keeps what is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub strict_provider: Option<bool>,
    /// Per-Space preferred accounts for this agent; left out keeps what is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub preferred_accounts: Option<Vec<AgentPreferredAccountDto>>,
    /// Optional runtime access mode requested for this Team Lead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub mode: Option<AccessMode>,
}

/// Who is requesting compute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub enum ActorKindDto {
    /// A persistent Space-scoped Team Lead answering in Channels, Threads, or owned Tasks.
    #[serde(rename_all = "camelCase")]
    TeamLead {
        /// Persistent agent identifier.
        #[serde(alias = "agent_id")]
        #[cfg_attr(
            feature = "validate",
            garde(custom(crate::rules::not_blank), length(min = 1, max = 64))
        )]
        agent_id: String,
    },
    /// A stateless Task Worker running a bounded Task or Subtask.
    #[serde(rename_all = "camelCase")]
    TaskWorker {
        /// Workload profile driving policy lookup.
        #[cfg_attr(feature = "validate", garde(skip))]
        profile: WorkerProfileDto,
        /// Bounded task identifier.
        #[serde(alias = "task_id")]
        #[cfg_attr(feature = "validate", garde(range(min = 1)))]
        task_id: i64,
    },
}

/// Decomposition and parallelism demand for quota-aware swarm gating.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SwarmDemandDto {
    /// Whether the task breaks down into independent work items.
    pub decomposable: bool,
    /// Whether the caller explicitly requested parallel execution.
    pub ultra_requested: bool,
    /// Estimated number of parallel sub-tasks or lanes.
    pub estimated_parts: u32,
    /// Estimated total tokens needed across the run (`0` uses configured run cap).
    pub estimated_tokens: u64,
    /// Whether parts require distinct worker profile capabilities.
    pub requires_heterogeneous_profiles: bool,
}

/// Selected swarm execution topology.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum SwarmModeDto {
    /// Sequential execution in a single session.
    #[serde(rename_all = "camelCase")]
    Single {
        /// Reason parallel execution downgraded, if applicable.
        #[serde(
            default,
            alias = "downgrade_reason",
            skip_serializing_if = "Option::is_none"
        )]
        downgrade_reason: Option<DowngradeReasonDto>,
        /// Optional single-session token budget.
        #[serde(
            default,
            alias = "token_budget",
            skip_serializing_if = "Option::is_none"
        )]
        token_budget: Option<u64>,
    },
    /// Native in-harness subagent fan-out on the selected primary target.
    #[serde(rename_all = "camelCase")]
    NativeSwarm {
        /// Maximum simultaneous subagents.
        #[serde(alias = "max_parallel")]
        max_parallel: u32,
        /// Total token budget scaled by remaining headroom.
        #[serde(alias = "token_budget")]
        token_budget: u64,
        /// Whether subagents should step down to lighter models.
        #[serde(alias = "allow_subagent_model_downgrade")]
        allow_subagent_model_downgrade: bool,
    },
    /// Cross-provider parallel worker DAG orchestrated across multiple targets.
    #[serde(rename_all = "camelCase")]
    MacroDag {
        /// Maximum concurrent cross-provider worker lanes.
        #[serde(alias = "max_parallel_lanes")]
        max_parallel_lanes: u32,
        /// Token budget allocated to each lane.
        #[serde(alias = "per_lane_token_budget")]
        per_lane_token_budget: u64,
        /// Whether lanes may span distinct engine drivers/providers.
        #[serde(default = "yes", alias = "allow_cross_provider_lanes")]
        allow_cross_provider_lanes: bool,
    },
}

/// Full swarm gating decision including owner approval and human-readable rationale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SwarmDecisionDto {
    /// Chosen execution topology and budget.
    pub mode: SwarmModeDto,
    /// Whether the coordinator must wait for owner approval before fan-out.
    pub requires_owner_approval: bool,
    /// Deterministic explanation suitable for UI telemetry and `[Swarm Budget]` headers.
    pub reason: String,
}

/// Concrete swarm budget embedded inside a [`ComputeDirectiveDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SwarmBudgetDto {
    /// Selected topology and topology-specific concurrency/budget fields.
    #[serde(flatten)]
    pub mode: SwarmModeDto,
    /// Whether owner confirmation is required prior to fan-out.
    pub requires_owner_approval: bool,
}

impl SwarmBudgetDto {
    /// Returns the maximum simultaneous subagents or lanes permitted by this budget.
    #[must_use]
    pub const fn max_parallel(&self) -> u32 {
        match self.mode {
            SwarmModeDto::Single { .. } => 1,
            SwarmModeDto::NativeSwarm { max_parallel, .. } => max_parallel,
            SwarmModeDto::MacroDag {
                max_parallel_lanes, ..
            } => max_parallel_lanes,
        }
    }

    /// Returns the total token budget permitted by this directive.
    #[must_use]
    pub const fn total_token_budget(&self, single_fallback: u64) -> u64 {
        match self.mode {
            SwarmModeDto::Single { token_budget, .. } => match token_budget {
                Some(v) => v,
                None => single_fallback,
            },
            SwarmModeDto::NativeSwarm { token_budget, .. } => token_budget,
            SwarmModeDto::MacroDag {
                max_parallel_lanes,
                per_lane_token_budget,
                ..
            } => per_lane_token_budget.saturating_mul(max_parallel_lanes as u64),
        }
    }
}

/// Snapshot of an active git worktree captured by a runner prior to handoff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GitWorktreeSnapshotDto {
    /// Filesystem path to the checked-out worktree on the runner.
    pub worktree_path: String,
    /// Active git branch name.
    pub branch: String,
    /// Base commit SHA when the task started.
    pub base_sha: String,
    /// Current `HEAD` commit SHA.
    pub head_sha: String,
    /// Paths currently staged in the git index.
    #[serde(default)]
    pub staged_files: Vec<String>,
    /// Output of `git diff --stat` for unstaged modifications.
    #[serde(default)]
    pub unstaged_diff_stat: String,
    /// Untracked file paths inside the worktree.
    #[serde(default)]
    pub untracked_files: Vec<String>,
}

/// Structured quota or rate-limit failure reported by a runner or driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct QuotaHitDto {
    /// Classification such as `"five_hour"`, `"seven_day"`, `"rate_limit"`, or `"overloaded"`.
    pub kind: String,
    /// Optional provider `Retry-After` hint in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<i64>,
    /// Optional absolute reset Unix timestamp in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_at_ms: Option<i64>,
    /// Diagnostic message from the driver.
    #[serde(default)]
    pub message: String,
}

/// Lossless cross-engine handoff payload attached to a [`ComputeDirectiveDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct HandoffPayloadDto {
    /// Preserved git worktree path, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    /// Preserved git branch name, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Scrubbed, character-bounded `[Handoff]` envelope injected as the first user turn.
    pub user_turn_envelope: String,
    /// Superseded `(device, instanceId)` target, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_target: Option<(String, String)>,
    /// Replacement `(device, instanceId)` target, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_target: Option<(String, String)>,
}

/// Authoritative instruction sent from the server coordinator to `opensecond-runner`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ComputeDirectiveDto {
    /// Unique identifier for audit logs and session reconciliation.
    pub directive_id: String,
    /// Requesting Space identifier.
    pub space_id: i64,
    /// Team Lead or stateless Task Worker requesting execution.
    pub actor: ActorKindDto,
    /// Exact target selected by the server coordinator.
    pub target: ComputeTargetDto,
    /// Optional monotonic fencing token for single-writer task safety.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fence_token: Option<u64>,
    /// Optional swarm budget enforced by the runner and server gates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swarm_budget: Option<SwarmBudgetDto>,
    /// Optional lossless cross-engine handoff payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<HandoffPayloadDto>,
    /// When `true`, the runner executes this exact target or refuses without local fallback.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub strict_directive: bool,
}

/// `POST /api/compute/preview` request body: dry-run target routing and swarm gating.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ComputePreviewRequest {
    /// Requesting Space identifier.
    #[cfg_attr(feature = "validate", garde(range(min = 1)))]
    pub space_id: i64,
    /// Team Lead or stateless Task Worker requesting compute.
    #[cfg_attr(feature = "validate", garde(dive))]
    pub actor: ActorKindDto,
    /// Optional explicit policy id overriding Space/Brain defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 64))))]
    pub policy_id: Option<String>,
    /// Active `(device, instanceId)` target, if simulating a live session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub current_target: Option<(String, String)>,
    /// Targets to exclude from selection.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub exclude_targets: Vec<(String, String)>,
    /// Increases preference for local/free or included-quota targets over metered APIs.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub prefer_low_cost: bool,
    /// Optional decomposition demand for swarm topology preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub swarm_demand: Option<SwarmDemandDto>,
}

/// `POST /api/compute/preview` response body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ComputePreviewResponse {
    /// Selected compute target.
    pub selected: ComputeTargetDto,
    /// Deterministic hysteresis routing score.
    pub score: f32,
    /// Whether `selected` shares the `continuationFamily` of `currentTarget`.
    pub same_family_as_current: bool,
    /// Whether switching from `currentTarget` to `selected` crosses engine families.
    pub requires_cross_engine_handoff: bool,
    /// Computed swarm decision when `swarmDemand` was supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swarm: Option<SwarmDecisionDto>,
    /// Authoritative directive that would be dispatched.
    pub directive: ComputeDirectiveDto,
}
