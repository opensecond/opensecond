//! Authoritative compute routing, hysteresis health tracking, Space compute grants, Agent Brain
//! resolution, lossless cross-engine handoffs, and quota-aware swarm gating (ADR 0047).

pub mod convert;
pub mod handoff;
mod migrate;
pub mod preferences;
pub mod roles;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jiff::Timestamp;
use opensecond_api::compute::{
    AgentBrainView, AgentBrainWrite, ComputeDirectiveDto, ComputePoliciesPage, ComputePolicyView,
    ComputePolicyWrite, ComputePreviewRequest, ComputePreviewResponse, SpaceComputeView,
    SpaceComputeWrite,
};
use opensecond_api::providers::ConfigValue;
use opensecond_core::agents::AgentId;
use opensecond_core::compute::{
    AccountHealthState, ActorKind, AgentBrain, AgentPreferredAccount, ComputeDecision,
    ComputeDirective, ComputePolicy, ComputeRequest, ComputeTarget, CostClass,
    DEFAULT_MAX_COOLDOWN_MS, DriverKind, HysteresisConfig, PolicyTier, QuotaHit,
    RoomComputeOverride, RoutingError, SpaceComputeGrant, SwarmBudget, SwarmCaps, SwarmDemand,
    TargetUsageSnapshot, WorkerProfile, advance_health_state_with_cap, driver_to_compute,
    select_compute,
};
use opensecond_core::providers::{DriverKind as CoreDriverKind, RuntimeMode};
use opensecond_core::task::Task;
use opensecond_core::{Clock, RoomId, SpaceId};
use opensecond_db::{Database, DbError, FailoverEventStore};

use crate::services::connections::access::SpaceAccess;
use crate::services::connections::catalog::Source;
use crate::services::pools::PoolService;
use crate::services::providers::ProviderService;
use crate::services::runners::RunnerService;

use self::roles::{AgentWork, ChatAsk, WorkResolution};

/// Default policy id created by startup migration for Personal Space coding tasks.
pub const PERSONAL_CODING_POLICY_ID: &str = "personal-coding";

/// Default policy id created by startup migration for Personal Space chat / main Team Lead.
pub const PERSONAL_CHAT_POLICY_ID: &str = "personal-chat";

/// Stable machine-readable error codes returned inside `ErrorBody.code`.
pub mod code {
    /// Deleting a policy currently referenced by a Brain or Space profile.
    pub const POLICY_IN_USE: &str = "policy_in_use";
    /// Target or grant is forbidden by Space `ReBAC` isolation or explicit Space compute grants.
    pub const SPACE_COMPUTE_DENIED: &str = "space_compute_denied";
}

/// Dependencies needed to build [`ComputeService`].
#[derive(Clone, Debug)]
pub struct ComputeParts {
    /// Database handle for compute policies, grants, brains, health, usage, spaces, tasks.
    pub db: Database,
    /// Provider inventory service (`--agent-accounts` + runner providers).
    pub providers: ProviderService,
    /// Runner registry/engines for live ACP model discovery and session counts.
    pub runners: RunnerService,
    /// Failover pool service for live cooldown overlays and event storage.
    pub pools: PoolService,
    /// Server clock.
    pub clock: Arc<dyn Clock>,
}

/// Errors returned by [`ComputeService`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ComputeError {
    /// Requested resource does not exist (404).
    #[error("{0}")]
    NotFound(String),
    /// Request failed validation or names an unknown provider instance (400).
    #[error("{0}")]
    Invalid(String),
    /// Policy id already exists on `POST` or state conflict (409).
    #[error("{0}")]
    Conflict(String),
    /// Deleting a policy that is still referenced by a Brain or Space profile (409).
    #[error("{0}")]
    PolicyInUse(String),
    /// Target/grant denied by Space isolation or explicit grants (403).
    #[error("{0}")]
    SpaceComputeDenied(String),
    /// Routing refusal (`opensecond-compute`).
    #[error(transparent)]
    Routing(#[from] RoutingError),
    /// Database error (500).
    #[error("database error")]
    Database(#[from] DbError),
}

/// Resolved Team Lead chat target and options for a room turn.
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent routing provenance flags for resolved chat turns"
)]
pub struct ResolvedChat {
    /// Agent identifier whose Brain was consulted (e.g. `"main"`).
    pub agent_id: String,
    /// Owning Space identifier.
    pub space_id: SpaceId,
    /// Selected compute target and routing metadata.
    pub decision: ComputeDecision,
    /// Effective driver options (from target and Brain defaults).
    pub options: BTreeMap<String, String>,
    /// Requested runtime access mode from the Brain, if set.
    pub mode: Option<RuntimeMode>,
    /// Policy id evaluated, if backed by a persisted policy.
    pub policy_id: Option<String>,
    /// Whether this room's owning agent has an explicit pinned target (`false` for inherited
    /// task threads and rooms without an explicit Brain primary override).
    pub has_own_target: bool,
    /// Whether the consulted agent's Brain has an explicit primary target configured (even inside
    /// a task thread).
    pub has_brain_target: bool,
    /// Whether the consulted agent's Brain explicitly names a fallback compute policy.
    pub has_explicit_brain_policy: bool,
    /// Explicit Claude/Anthropic model id from the agent's Brain primary target, if any.
    pub brain_claude_model: Option<String>,
    /// Whether this agent stays locked to its configured provider without cross-provider fallback.
    pub strict_provider: bool,
    /// Whether the agent's preference for this `(space_id, driver)` explicitly selects Automatic.
    pub automatic_account: bool,
    /// Server-local preferred account id for `(space_id, driver)`, when explicitly pinned.
    pub preferred_account: Option<String>,
}

/// Direct `agent_brains` fallback values for server-side Claude execution when full Space
/// compute routing yields no decision.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrainClaudeFallback {
    /// Explicit Claude/Anthropic model id from `brain.primary`, if configured.
    pub model: Option<String>,
    /// Settled reasoning effort (including `low_effort_events` clamping on event turns).
    pub effort: Option<String>,
    /// Requested runtime access mode from the Brain, if set.
    pub mode: Option<RuntimeMode>,
}

/// Resolved Task Worker execution directive and swarm budget for a bounded task.
#[derive(Clone, Debug)]
pub struct ResolvedWorker {
    /// Space identifier owning the task.
    pub space_id: SpaceId,
    /// Workload profile selected for the task.
    pub profile: WorkerProfile,
    /// Policy evaluated to select the target.
    pub policy: ComputePolicy,
    /// Routing decision (target, hysteresis score, swarm topology decision).
    pub decision: ComputeDecision,
    /// Authoritative directive for server or runner execution.
    pub directive: ComputeDirective,
    /// Optional swarm budget when `swarmDemand` was evaluated.
    pub swarm_budget: Option<SwarmBudget>,
    /// Human-readable swarm rationale when computed.
    pub swarm_reason: Option<String>,
}

/// Arguments for resolving a bounded Task Worker compute target and swarm budget.
#[derive(Clone, Debug)]
pub struct WorkerComputeAsk<'a> {
    /// Task being executed.
    pub task: &'a Task,
    /// Workload profile (`Coding`, `Analysis`, `Research`, `Ops`).
    pub profile: WorkerProfile,
    /// Optional decomposition demand for swarm gating.
    pub swarm_demand: Option<SwarmDemand>,
    /// Server safety caps for swarm topology.
    pub swarm_caps: SwarmCaps,
    /// Optional monotonic fence token bound to the worker claim.
    pub fence_token: Option<u64>,
    /// Targets excluded from selection (for example already failed in this turn).
    pub exclude_targets: Vec<(String, String)>,
    /// What the task's agent runs its work on, ahead of the Space's worker policy
    /// ([`ComputeService::resolve_agent_work`]).
    pub work: Option<WorkResolution>,
}

/// Normalized discovered provider instance from `ProviderService` + `UsageStore`.
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "normalized inventory flags mirror provider capabilities"
)]
pub(crate) struct InventoryItem {
    pub device: String,
    pub instance_id: String,
    pub driver: DriverKind,
    pub continuation_family: String,
    pub models: Vec<String>,
    pub enabled: bool,
    pub logged_in: bool,
    pub opt_in: bool,
    pub cost_class: CostClass,
    pub supports_native_swarm: bool,
    pub used_5h: Option<f64>,
    pub used_7d: Option<f64>,
    pub resets_5h: Option<Timestamp>,
    pub resets_7d: Option<Timestamp>,
    pub limited_until: Option<Timestamp>,
}

impl InventoryItem {
    pub(crate) fn default_model(&self) -> String {
        self.models
            .first()
            .cloned()
            .unwrap_or_else(|| match self.driver {
                DriverKind::Claude | DriverKind::Http => "claude-opus-4-6".to_owned(),
                DriverKind::Acp => "gemini-2.5-pro".to_owned(),
                DriverKind::Codex => "gpt-5.4".to_owned(),
                DriverKind::OpenCode => "opencode/default".to_owned(),
            })
    }

    pub(crate) fn to_target(
        &self,
        model_override: Option<&str>,
        options: BTreeMap<String, String>,
    ) -> ComputeTarget {
        ComputeTarget {
            device: self.device.clone(),
            instance_id: self.instance_id.clone(),
            driver: self.driver,
            continuation_family: self.continuation_family.clone(),
            model: model_override
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map_or_else(|| self.default_model(), str::to_owned),
            options,
            cost_class: self.cost_class,
            supports_native_swarm: self.supports_native_swarm,
            supports_guarded_gate: true,
        }
    }
}

struct ComputeRuntime {
    active_sessions: Mutex<BTreeMap<(String, String), u32>>,
    active_lead_target: Mutex<Option<(String, String)>>,
    directive_seq: AtomicU64,
}

impl Default for ComputeRuntime {
    fn default() -> Self {
        Self {
            active_sessions: Mutex::new(BTreeMap::new()),
            active_lead_target: Mutex::new(None),
            directive_seq: AtomicU64::new(1),
        }
    }
}

/// Authoritative compute routing service shared across chat, tasks, workers, and runners.
#[derive(Clone)]
pub struct ComputeService {
    parts: Arc<ComputeParts>,
    runtime: Arc<ComputeRuntime>,
}

impl std::fmt::Debug for ComputeService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ComputeService").finish_non_exhaustive()
    }
}

impl ComputeService {
    /// Builds [`ComputeService`] from `parts`.
    #[must_use]
    pub fn new(parts: ComputeParts) -> Self {
        Self {
            parts: Arc::new(parts),
            runtime: Arc::new(ComputeRuntime::default()),
        }
    }

    pub(crate) fn db(&self) -> &Database {
        &self.parts.db
    }

    pub(crate) fn clock(&self) -> &Arc<dyn Clock> {
        &self.parts.clock
    }

    pub(crate) fn failover_events(&self) -> FailoverEventStore {
        self.parts.db.failover_events()
    }

    pub(crate) fn next_directive_id(&self) -> String {
        let seq = self.runtime.directive_seq.fetch_add(1, Ordering::Relaxed);
        let now_ms = self.parts.clock.now().as_millisecond();
        format!("dir-{now_ms}-{seq}")
    }

    fn lock_sessions(&self) -> MutexGuard<'_, BTreeMap<(String, String), u32>> {
        self.runtime
            .active_sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_lead(&self) -> MutexGuard<'_, Option<(String, String)>> {
        self.runtime
            .active_lead_target
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Increments the live concurrent session count for `(device, instance_id)`.
    pub fn acquire_session(&self, device: &str, instance_id: &str) {
        let mut guard = self.lock_sessions();
        let entry = guard
            .entry((device.to_owned(), instance_id.to_owned()))
            .or_insert(0);
        *entry = entry.saturating_add(1);
    }

    /// Decrements the live concurrent session count for `(device, instance_id)`.
    pub fn release_session(&self, device: &str, instance_id: &str) {
        let mut guard = self.lock_sessions();
        let key = (device.to_owned(), instance_id.to_owned());
        if let Some(count) = guard.get_mut(&key) {
            if *count <= 1 {
                guard.remove(&key);
            } else {
                *count -= 1;
            }
        }
    }

    /// Active `(device, instanceId)` currently running Main Team Lead turns in memory.
    #[must_use]
    pub fn active_assistant_instance(&self) -> Option<(String, String)> {
        self.lock_lead().clone()
    }

    /// Records the `(device, instanceId)` currently running Main Team Lead turns in memory.
    pub fn set_active_assistant_instance(&self, target: Option<(String, String)>) {
        *self.lock_lead() = target;
    }

    /// Lists all configured compute policies (`GET /api/compute/policies`).
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`] if loading policies fails.
    pub async fn list_policies(&self) -> Result<ComputePoliciesPage, ComputeError> {
        let stored = self.parts.db.compute().list_policies().await?;
        Ok(ComputePoliciesPage {
            policies: stored.iter().map(convert::policy_to_api).collect(),
        })
    }

    /// Creates a new compute policy (`POST /api/compute/policies`).
    ///
    /// # Errors
    ///
    /// [`ComputeError::Invalid`], [`ComputeError::Conflict`], or [`ComputeError::Database`].
    pub async fn create_policy(
        &self,
        write: &ComputePolicyWrite,
    ) -> Result<ComputePolicyView, ComputeError> {
        let id = match write.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => validate_policy_id(raw)?,
            None => slug_policy_id(&write.label)?,
        };
        if self.parts.db.compute().get_policy(&id).await?.is_some() {
            return Err(ComputeError::Conflict(format!(
                "Compute policy `{id}` already exists."
            )));
        }
        let policy = convert::policy_from_write(id, write);
        validate_policy(&policy)?;
        let saved = self
            .parts
            .db
            .compute()
            .upsert_policy(&policy, self.parts.clock.now())
            .await?;
        Ok(convert::policy_to_api(&saved))
    }

    /// Creates or replaces a compute policy by `id` (`PUT /api/compute/policies/{id}`).
    ///
    /// # Errors
    ///
    /// [`ComputeError::Invalid`] or [`ComputeError::Database`].
    pub async fn upsert_policy(
        &self,
        id: &str,
        write: &ComputePolicyWrite,
    ) -> Result<ComputePolicyView, ComputeError> {
        let id = validate_policy_id(id)?;
        let policy = convert::policy_from_write(id, write);
        validate_policy(&policy)?;
        let saved = self
            .parts
            .db
            .compute()
            .upsert_policy(&policy, self.parts.clock.now())
            .await?;
        Ok(convert::policy_to_api(&saved))
    }

    /// Deletes compute policy `id` if unused (`DELETE /api/compute/policies/{id}`).
    ///
    /// # Errors
    ///
    /// [`ComputeError::PolicyInUse`], [`ComputeError::NotFound`], or [`ComputeError::Database`].
    pub async fn delete_policy(&self, id: &str) -> Result<(), ComputeError> {
        let id = validate_policy_id(id)?;
        if self.parts.db.compute().get_policy(&id).await?.is_none() {
            return Err(ComputeError::NotFound(format!(
                "Compute policy `{id}` was not found."
            )));
        }
        if self.parts.db.compute().is_policy_in_use(&id).await? {
            return Err(ComputeError::PolicyInUse(format!(
                "Compute policy `{id}` is referenced by an Agent Brain or Space profile."
            )));
        }
        let _ = self.parts.db.compute().delete_policy(&id).await?;
        Ok(())
    }

    /// Reads compute grants and profile policy bindings for `space_id` (`GET /api/spaces/{id}/compute`).
    ///
    /// # Errors
    ///
    /// [`ComputeError::NotFound`] or [`ComputeError::Database`].
    pub async fn get_space_compute(
        &self,
        space_id: SpaceId,
    ) -> Result<SpaceComputeView, ComputeError> {
        if self.parts.db.spaces().get(space_id).await?.is_none() {
            return Err(ComputeError::NotFound(format!(
                "Space {} was not found.",
                space_id.get()
            )));
        }
        let cfg = self.parts.db.compute().get_space_config(space_id).await?;
        let grants = self.parts.db.compute().list_space_grants(space_id).await?;
        let effective = self.effective_grants_for_space(space_id).await?;
        Ok(convert::space_config_to_api(
            space_id,
            cfg.as_ref(),
            &grants,
            &effective,
        ))
    }

    /// Updates explicit compute grants and policy mappings for `space_id` (`PUT /api/spaces/{id}/compute`).
    ///
    /// # Errors
    ///
    /// [`ComputeError::NotFound`], [`ComputeError::Invalid`], [`ComputeError::SpaceComputeDenied`],
    /// or [`ComputeError::Database`].
    pub async fn set_space_compute(
        &self,
        space_id: SpaceId,
        write: &SpaceComputeWrite,
    ) -> Result<SpaceComputeView, ComputeError> {
        if self.parts.db.spaces().get(space_id).await?.is_none() {
            return Err(ComputeError::NotFound(format!(
                "Space {} was not found.",
                space_id.get()
            )));
        }

        let grants = self.validate_space_grants(space_id, &write.grants).await?;
        let default_chat_policy = write
            .default_chat_policy_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(chat_policy_id) = default_chat_policy
            && self
                .parts
                .db
                .compute()
                .get_policy(chat_policy_id)
                .await?
                .is_none()
        {
            return Err(ComputeError::NotFound(format!(
                "Compute policy `{chat_policy_id}` was not found."
            )));
        }
        let worker_policies = self
            .validate_worker_policies(&write.worker_policies)
            .await?;

        let saved = self
            .parts
            .db
            .compute()
            .set_space_config(
                space_id,
                default_chat_policy,
                &worker_policies,
                &grants,
                true,
                self.parts.clock.now(),
            )
            .await?;
        let stored_grants = self.parts.db.compute().list_space_grants(space_id).await?;
        let effective = self.effective_grants_for_space(space_id).await?;
        Ok(convert::space_config_to_api(
            space_id,
            Some(&saved),
            &stored_grants,
            &effective,
        ))
    }

    async fn validate_space_grants(
        &self,
        space_id: SpaceId,
        raw_grants: &[opensecond_api::compute::SpaceComputeGrantDto],
    ) -> Result<Vec<SpaceComputeGrant>, ComputeError> {
        let inventory = self.collect_inventory().await?;
        let bindings = self.parts.db.connections().bindings().await?;
        let access = SpaceAccess::new().map_err(|e| ComputeError::Invalid(e.to_string()))?;
        let (tuples, bound) =
            SpaceAccess::hydrate(&bindings).map_err(|e| ComputeError::Invalid(e.to_string()))?;

        let mut grants = Vec::with_capacity(raw_grants.len());
        let mut seen = BTreeSet::new();
        for g in raw_grants {
            let device = g.device.trim();
            let instance_id = g.instance_id.trim();
            if has_wildcard(device)
                || has_wildcard(instance_id)
                || device.is_empty()
                || instance_id.is_empty()
            {
                return Err(ComputeError::Invalid(
                    "Space compute grants must name concrete (device, instanceId) tuples without wildcards."
                        .to_owned(),
                ));
            }
            if !inventory
                .iter()
                .any(|item| item.device == device && item.instance_id == instance_id)
            {
                return Err(ComputeError::Invalid(format!(
                    "Unknown provider instance ({device}, {instance_id})."
                )));
            }
            let obj = Source::Provider {
                device: device.to_owned(),
                instance: instance_id.to_owned(),
            }
            .object();
            if bound.contains(&obj)
                && !access
                    .usable_from(&tuples, &bound, &obj, space_id)
                    .map_err(|e| ComputeError::SpaceComputeDenied(e.to_string()))?
            {
                return Err(ComputeError::SpaceComputeDenied(format!(
                    "Provider instance {device}/{instance_id} is not permitted in Space {}.",
                    space_id.get()
                )));
            }
            if seen.insert((device.to_owned(), instance_id.to_owned())) {
                grants.push(SpaceComputeGrant {
                    space_id: space_id.get(),
                    device: device.to_owned(),
                    instance_id: instance_id.to_owned(),
                });
            }
        }
        Ok(grants)
    }

    async fn validate_worker_policies(
        &self,
        raw: &BTreeMap<opensecond_api::compute::WorkerProfileDto, String>,
    ) -> Result<BTreeMap<WorkerProfile, String>, ComputeError> {
        let mut worker_policies = BTreeMap::new();
        for (profile, policy_id) in raw {
            let trimmed = policy_id.trim();
            if trimmed.is_empty() {
                return Err(ComputeError::Invalid(
                    "Worker profile policy id must not be blank.".to_owned(),
                ));
            }
            if self.parts.db.compute().get_policy(trimmed).await?.is_none() {
                return Err(ComputeError::NotFound(format!(
                    "Compute policy `{trimmed}` was not found."
                )));
            }
            worker_policies.insert(convert::profile_from_api(*profile), trimmed.to_owned());
        }
        Ok(worker_policies)
    }

    /// Reads an agent's persistent Brain compute binding (`GET /api/agents/{id}/brain`).
    ///
    /// # Errors
    ///
    /// [`ComputeError::NotFound`] or [`ComputeError::Database`].
    pub async fn get_agent_brain(&self, agent_id: &str) -> Result<AgentBrainView, ComputeError> {
        let _ = self.agent_home_space(agent_id).await?;
        let brain = self.parts.db.compute().get_brain(agent_id).await?;
        Ok(convert::brain_to_api(agent_id, brain.as_ref()))
    }

    /// Updates an agent's persistent Brain compute binding (`PUT /api/agents/{id}/brain`).
    ///
    /// # Errors
    ///
    /// [`ComputeError::NotFound`], [`ComputeError::Invalid`], [`ComputeError::SpaceComputeDenied`],
    /// or [`ComputeError::Database`].
    pub async fn set_agent_brain(
        &self,
        agent_id: &str,
        write: &AgentBrainWrite,
    ) -> Result<AgentBrainView, ComputeError> {
        let home_space = self.agent_home_space(agent_id).await?;
        let brain = self
            .validate_agent_brain_for_space(agent_id, home_space, write)
            .await?;

        let saved = self
            .parts
            .db
            .compute()
            .set_brain(&brain, self.parts.clock.now())
            .await?;
        Ok(convert::brain_to_api(agent_id, Some(&saved)))
    }

    /// Clears an agent's persistent Brain compute override, reverting it to Auto routing.
    ///
    /// # Errors
    ///
    /// [`ComputeError::NotFound`] or [`ComputeError::Database`].
    pub async fn clear_agent_brain(&self, agent_id: &str) -> Result<AgentBrainView, ComputeError> {
        let _ = self.agent_home_space(agent_id).await?;
        let _ = self.parts.db.compute().delete_brain(agent_id).await?;
        Ok(convert::brain_to_api(agent_id, None))
    }

    /// Validates `write` for an Agent residing in `home_space` (before or after Agent creation).
    ///
    /// # Errors
    ///
    /// [`ComputeError::Invalid`], [`ComputeError::SpaceComputeDenied`],
    /// [`ComputeError::NotFound`], or [`ComputeError::Database`].
    pub(crate) async fn validate_agent_brain_for_space(
        &self,
        agent_id: &str,
        home_space: SpaceId,
        write: &AgentBrainWrite,
    ) -> Result<AgentBrain, ComputeError> {
        let saved = self.parts.db.compute().get_brain(agent_id).await?;
        let brain = convert::brain_from_write(agent_id, write, saved.as_ref())?;
        // A work target the write leaves out was allowed when it was saved: where it runs
        // checks it again.
        let written = [
            brain.primary.as_ref(),
            brain.work.as_ref().filter(|_| write.work.is_some()),
        ];
        for target in written.into_iter().flatten() {
            validate_target(target)?;
            self.ensure_target_permitted_in_space(home_space, target)
                .await?;
        }
        if let Some(policy_id) = &brain.policy_id
            && self
                .parts
                .db
                .compute()
                .get_policy(policy_id)
                .await?
                .is_none()
        {
            return Err(ComputeError::NotFound(format!(
                "Compute policy `{policy_id}` was not found."
            )));
        }
        if write.preferred_accounts.is_some() && !brain.preferred_accounts.is_empty() {
            let inventory = self.collect_inventory().await?;
            let mut seen_keys = BTreeSet::new();
            for pref in &brain.preferred_accounts {
                let key = (pref.space_id, pref.driver);
                if !seen_keys.insert(key) {
                    return Err(ComputeError::Invalid(format!(
                        "Duplicate preferred account entry for Space {} and driver {:?}.",
                        pref.space_id.get(),
                        pref.driver
                    )));
                }
                if self.parts.db.spaces().get(pref.space_id).await?.is_none() {
                    return Err(ComputeError::NotFound(format!(
                        "Space {} was not found.",
                        pref.space_id.get()
                    )));
                }
                match (&pref.device, &pref.instance_id) {
                    (None, None) => {}
                    (Some(device), Some(instance_id)) => {
                        if has_wildcard(device)
                            || has_wildcard(instance_id)
                            || device.is_empty()
                            || instance_id.is_empty()
                        {
                            return Err(ComputeError::Invalid(
                                "Preferred account device and instanceId must be non-blank and free of wildcards."
                                    .to_owned(),
                            ));
                        }
                        let Some(item) = inventory
                            .iter()
                            .find(|i| &i.device == device && &i.instance_id == instance_id)
                        else {
                            return Err(ComputeError::Invalid(format!(
                                "Unknown provider instance ({device}, {instance_id})."
                            )));
                        };
                        if !drivers_match(pref.driver, item.driver) {
                            return Err(ComputeError::Invalid(format!(
                                "Preferred account ({device}, {instance_id}) uses driver {:?}, which does not match {:?}.",
                                item.driver, pref.driver
                            )));
                        }
                        let target = item.to_target(None, BTreeMap::new());
                        self.ensure_target_permitted_in_space(pref.space_id, &target)
                            .await?;
                    }
                    _ => {
                        return Err(ComputeError::Invalid(
                            "Preferred account must specify both device and instanceId, or omit both for Automatic."
                                .to_owned(),
                        ));
                    }
                }
            }
        }
        Ok(brain)
    }

    /// Read-only simulation of `select_compute` and `decide_swarm_mode` (`POST /api/compute/preview`).
    ///
    /// # Errors
    ///
    /// [`ComputeError::NotFound`], [`ComputeError::Invalid`], [`ComputeError::Routing`],
    /// or [`ComputeError::Database`].
    pub async fn preview(
        &self,
        req: &ComputePreviewRequest,
    ) -> Result<ComputePreviewResponse, ComputeError> {
        let space_id = SpaceId::new(req.space_id);
        if self.parts.db.spaces().get(space_id).await?.is_none() {
            return Err(ComputeError::NotFound(format!(
                "Space {} was not found.",
                req.space_id
            )));
        }
        let actor = convert::actor_from_api(&req.actor);
        let policy = self
            .resolve_policy_for_actor(space_id, &actor, req.policy_id.as_deref())
            .await?;
        let grants = self.effective_grants_for_space(space_id).await?;
        let now = self.parts.clock.now();
        let snapshots = self
            .hydrate_snapshots(now, policy.max_cooldown_ms, false)
            .await?;
        let demand = req
            .swarm_demand
            .as_ref()
            .map(convert::swarm_demand_from_api);
        let swarm_caps = SwarmCaps::default();
        let compute_req = ComputeRequest {
            space_id: space_id.get(),
            actor: actor.clone(),
            policy,
            grants,
            snapshots,
            current_target: req.current_target.clone(),
            exclude_targets: req.exclude_targets.clone(),
            prefer_low_cost: req.prefer_low_cost,
            swarm_demand: demand,
            swarm_caps,
            hysteresis: HysteresisConfig::default(),
            now_ms: now.as_millisecond(),
        };

        let decision = select_compute(&compute_req)?;
        let swarm_budget = decision
            .swarm
            .as_ref()
            .map(|s| SwarmBudget::from_decision(s, swarm_caps.max_run_tokens));
        let single_budget = swarm_budget
            .as_ref()
            .filter(|b| matches!(b.mode, opensecond_core::compute::SwarmMode::Single { .. }))
            .map(|b| b.token_budget);
        let directive = ComputeDirective {
            directive_id: format!("preview-{}", now.as_millisecond()),
            space_id: space_id.get(),
            actor,
            target: decision.selected.clone(),
            fence_token: None,
            swarm_budget,
            strict_directive: true,
        };
        let directive_dto: ComputeDirectiveDto = convert::directive_to_api(&directive, None);

        Ok(ComputePreviewResponse {
            selected: convert::target_to_api(&decision.selected),
            score: decision.score,
            same_family_as_current: decision.same_family_as_current,
            requires_cross_engine_handoff: decision.requires_cross_engine_handoff,
            swarm: decision
                .swarm
                .as_ref()
                .map(|s| convert::swarm_decision_to_api(s, single_budget)),
            directive: directive_dto,
        })
    }

    /// Builds a strict or advisory [`ComputeDirectiveDto`] for a resolved [`AgentWork`] target.
    #[must_use]
    pub fn directive_for_work(
        &self,
        space_id: SpaceId,
        task_id: i64,
        profile: WorkerProfile,
        work: &AgentWork,
    ) -> ComputeDirectiveDto {
        let directive = ComputeDirective {
            directive_id: self.next_directive_id(),
            space_id: space_id.get(),
            actor: ActorKind::TaskWorker { profile, task_id },
            target: work.target.clone(),
            fence_token: None,
            swarm_budget: None,
            strict_directive: work.strict_provider,
        };
        convert::directive_to_api(&directive, None)
    }

    /// Resolves Team Lead target + Brain options/mode for a chat room.
    ///
    /// # Errors
    ///
    /// [`ComputeError`] when persisted policies exist and refuse routing or DB fails.
    pub async fn resolve_room_chat(
        &self,
        room_id: RoomId,
    ) -> Result<Option<ResolvedChat>, ComputeError> {
        self.resolve_chat(ChatAsk::of(room_id)).await
    }

    /// Returns `(space_id, permitted_account_ids)` for server-local Claude accounts granted to
    /// `room_id`'s Space via `Self::effective_grants_for_space`.
    ///
    /// # Errors
    ///
    /// [`ComputeError`] when reading Space metadata or grants fails.
    pub async fn permitted_server_claude_accounts_for_room(
        &self,
        room_id: RoomId,
    ) -> Result<(SpaceId, Vec<String>), ComputeError> {
        let space_id = self.room_space_id(room_id).await?;
        let grants = self.effective_grants_for_space(space_id).await?;
        let ids = grants
            .into_iter()
            .filter(|g| g.device == crate::services::providers::SERVER_DEVICE)
            .map(|g| g.instance_id)
            .collect();
        Ok((space_id, ids))
    }

    /// Looks up the effective per-room compute override for `room_id`, walking ancestor `parent`
    /// rooms (up to 8 hops, cycle-safe) when `room_id` has no direct override. Returns `(override,
    /// is_own)` so child threads inherit their host channel's override with `own == false`.
    async fn resolve_room_override_with_inheritance(
        &self,
        room_id: RoomId,
    ) -> Result<Option<(RoomComputeOverride, bool)>, ComputeError> {
        if let Some(ov) = self.parts.db.compute().get_room_override(room_id).await? {
            return Ok(Some((ov, true)));
        }
        let mut current = room_id;
        let mut visited = std::collections::HashSet::from([room_id]);
        for _ in 0..8 {
            let Some(parent) = self
                .parts
                .db
                .rooms()
                .get(current)
                .await?
                .and_then(|r| r.parent)
            else {
                break;
            };
            if !visited.insert(parent) {
                break;
            }
            if let Some(ov) = self.parts.db.compute().get_room_override(parent).await? {
                return Ok(Some((ov, false)));
            }
            current = parent;
        }
        Ok(None)
    }

    /// [`Self::resolve_room_chat`] for one turn: another agent's in the room, or one the
    /// server's own event started.
    ///
    /// # Errors
    ///
    /// As [`Self::resolve_room_chat`].
    #[expect(
        clippy::too_many_lines,
        reason = "resolves Space grants, per-Space preferred accounts, live cooldown snapshots, policy tiers, and settled options"
    )]
    pub async fn resolve_chat(
        &self,
        ask: ChatAsk<'_>,
    ) -> Result<Option<ResolvedChat>, ComputeError> {
        let room_id = ask.room;
        let (room_override, own_override) =
            match self.resolve_room_override_with_inheritance(room_id).await? {
                Some((ov, own)) => (Some(ov), own),
                None => (None, false),
            };
        let space_id = self.room_space_id(room_id).await?;
        let agent_id = match ask.agent {
            Some(agent) => agent.as_str().to_owned(),
            None => self.scope_agent(room_id).await?.as_str().to_owned(),
        };
        let brain = self.parts.db.compute().get_brain(&agent_id).await?;
        let is_task_thread = self
            .parts
            .db
            .rooms()
            .get(room_id)
            .await?
            .is_some_and(|r| r.task.is_some());
        let has_brain_target = brain.as_ref().is_some_and(|b| b.primary.is_some());
        let has_explicit_brain_policy = brain.as_ref().is_some_and(|b| b.policy_id.is_some());
        let brain_claude_model = brain_claude_model(brain.as_ref());
        let has_own_target = own_override || (!is_task_thread && has_brain_target);
        let strict_provider =
            room_override.is_none() && brain.as_ref().is_some_and(|b| b.strict_provider);
        let inventory = self.collect_inventory().await?;
        let policy = self
            .resolve_chat_policy(
                space_id,
                &agent_id,
                room_override.as_ref(),
                brain.as_ref(),
                strict_provider,
                &inventory,
            )
            .await?;
        let Some((policy_id, mut policy)) = policy else {
            return Ok(None);
        };
        let grants = self.effective_grants_for_space(space_id).await?;
        let mut automatic_account = false;
        let mut preferred_account: Option<String> = None;
        let mut preferred_target: Option<(String, String)> = None;
        if room_override.is_none()
            && let Some(primary) = brain.as_ref().and_then(|b| b.primary.as_ref())
        {
            let is_granted = |dev: &str, inst: &str| {
                grants
                    .iter()
                    .any(|g| g.device == dev && g.instance_id == inst)
            };
            let permitted_same_driver: Vec<ComputeTarget> = inventory
                .iter()
                .filter(|item| {
                    item.enabled
                        && drivers_match(primary.driver, item.driver)
                        && is_granted(&item.device, &item.instance_id)
                })
                .map(|item| item.to_target(Some(&primary.model), primary.options.clone()))
                .collect();
            let pref = brain
                .as_ref()
                .and_then(|b| b.preferred_account_for(space_id, primary.driver));
            match pref {
                Some(AgentPreferredAccount {
                    device: Some(dev),
                    instance_id: Some(inst),
                    ..
                }) if is_granted(dev, inst) => {
                    preferred_target = Some((dev.clone(), inst.clone()));
                    if dev == crate::services::providers::SERVER_DEVICE {
                        preferred_account = Some(inst.clone());
                    }
                    policy = apply_preferred_tiers(
                        policy,
                        Some((dev.as_str(), inst.as_str())),
                        &permitted_same_driver,
                        strict_provider,
                        primary.driver,
                    );
                }
                Some(AgentPreferredAccount {
                    device: Some(_),
                    instance_id: Some(_),
                    ..
                }) => {
                    policy = apply_preferred_tiers(
                        policy,
                        None,
                        &permitted_same_driver,
                        strict_provider,
                        primary.driver,
                    );
                }
                Some(AgentPreferredAccount {
                    device: None,
                    instance_id: None,
                    ..
                }) => {
                    automatic_account = true;
                    policy = apply_preferred_tiers(
                        policy,
                        None,
                        &permitted_same_driver,
                        strict_provider,
                        primary.driver,
                    );
                }
                _ => {
                    let primary_allowed = is_granted(&primary.device, &primary.instance_id);
                    if primary_allowed {
                        policy = apply_preferred_tiers(
                            policy,
                            Some((primary.device.as_str(), primary.instance_id.as_str())),
                            &permitted_same_driver,
                            strict_provider,
                            primary.driver,
                        );
                    } else if !permitted_same_driver.is_empty() {
                        policy = apply_preferred_tiers(
                            policy,
                            None,
                            &permitted_same_driver,
                            strict_provider,
                            primary.driver,
                        );
                    }
                }
            }
        }
        let now = self.parts.clock.now();
        let snapshots = self
            .hydrate_snapshots(now, policy.max_cooldown_ms, true)
            .await?;
        let current_target = if let Some(ov) = room_override.as_ref() {
            let mut found = false;
            let mut healthy = false;
            for snap in &snapshots {
                if snap.device == ov.target.device && snap.instance_id == ov.target.instance_id {
                    found = true;
                    healthy = matches!(
                        snap.health,
                        AccountHealthState::Healthy | AccountHealthState::Draining { .. }
                    );
                    break;
                }
            }
            (!found || healthy).then(|| (ov.target.device.clone(), ov.target.instance_id.clone()))
        } else {
            let preferred_is_healthy = preferred_target.as_ref().is_some_and(|(dev, inst)| {
                snapshots.iter().any(|s| {
                    s.device == *dev
                        && s.instance_id == *inst
                        && matches!(
                            s.health,
                            AccountHealthState::Healthy | AccountHealthState::Draining { .. }
                        )
                })
            });
            if preferred_is_healthy {
                preferred_target
            } else if agent_id == AgentId::MAIN.as_str() {
                self.active_assistant_instance()
            } else {
                None
            }
        };
        let compute_req = ComputeRequest {
            space_id: space_id.get(),
            actor: ActorKind::TeamLead {
                agent_id: agent_id.clone(),
            },
            policy,
            grants,
            snapshots,
            current_target,
            exclude_targets: Vec::new(),
            prefer_low_cost: false,
            swarm_demand: None,
            swarm_caps: SwarmCaps::default(),
            hysteresis: HysteresisConfig::default(),
            now_ms: now.as_millisecond(),
        };
        let mut decision = select_compute(&compute_req)?;
        if let Some(ov) = room_override.as_ref() {
            decision.selected.options.extend(ov.options.clone());
        }
        let (selected, options) = self
            .settled_chat(decision.selected, brain.as_ref(), ask.event)
            .await?;
        decision.selected = selected;
        let mode = room_override
            .as_ref()
            .and_then(|ov| ov.mode)
            .or_else(|| brain.and_then(|b| b.mode));
        Ok(Some(ResolvedChat {
            agent_id,
            space_id,
            decision,
            options,
            mode,
            policy_id,
            has_own_target,
            has_brain_target,
            has_explicit_brain_policy,
            brain_claude_model,
            strict_provider,
            automatic_account,
            preferred_account,
        }))
    }

    async fn resolve_chat_policy(
        &self,
        space_id: SpaceId,
        agent_id: &str,
        room_override: Option<&RoomComputeOverride>,
        brain: Option<&AgentBrain>,
        strict_provider: bool,
        inventory: &[InventoryItem],
    ) -> Result<Option<(Option<String>, ComputePolicy)>, ComputeError> {
        let base_result = self
            .resolve_policy_for_actor(
                space_id,
                &ActorKind::TeamLead {
                    agent_id: agent_id.to_owned(),
                },
                None,
            )
            .await;

        if let Some(ov) = room_override {
            return match base_result {
                Ok(base) => {
                    let mut policy = roles::preferring(ov.target.clone(), base, false);
                    policy.allow_cross_provider_handoff = true;
                    Ok(Some((Some(policy.id.clone()), policy)))
                }
                Err(ComputeError::NotFound(_)) => {
                    let policy = self
                        .build_policy_from_inventory(
                            "ephemeral-chat",
                            "Ephemeral Chat",
                            Some(ov.target.clone()),
                            inventory,
                        )
                        .unwrap_or_else(|| ComputePolicy {
                            id: "ephemeral-chat".to_owned(),
                            label: "Ephemeral Chat".to_owned(),
                            tiers: vec![PolicyTier {
                                priority: 0,
                                target: ov.target.clone(),
                                opt_in_only: false,
                            }],
                            max_cooldown_ms: DEFAULT_MAX_COOLDOWN_MS,
                            allow_cross_provider_handoff: true,
                        });
                    Ok(Some((None, policy)))
                }
                Err(other) => Err(other),
            };
        }

        match base_result {
            Ok(policy) => Ok(Some((Some(policy.id.clone()), policy))),
            Err(ComputeError::NotFound(_)) => {
                let primary = brain.and_then(|b| b.primary.clone());
                Ok(self
                    .build_policy_from_inventory(
                        "ephemeral-chat",
                        "Ephemeral Chat",
                        primary.clone(),
                        inventory,
                    )
                    .map(|mut policy| {
                        if strict_provider && let Some(primary) = primary {
                            policy = roles::preferring(primary, policy, true);
                        }
                        (None, policy)
                    }))
            }
            Err(other) => Err(other),
        }
    }

    /// Reads `agent`'s persisted Brain directly when full Space/inventory compute routing
    /// returns no decision, resolving its Claude/HTTP model, event-settled effort, and mode.
    ///
    /// Never returns an account pin so Space grants and cooldown health remain enforced.
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`] when reading `agent_brains` fails.
    pub async fn resolve_brain_claude_fallback(
        &self,
        agent: &AgentId,
        event: bool,
    ) -> Result<Option<BrainClaudeFallback>, ComputeError> {
        let Some(brain) = self.parts.db.compute().get_brain(agent.as_str()).await? else {
            return Ok(None);
        };
        let (model, effort) = match brain.primary.as_ref() {
            Some(primary) if matches!(primary.driver, DriverKind::Claude | DriverKind::Http) => {
                let (settled, options) = self
                    .settled_chat(primary.clone(), Some(&brain), event)
                    .await?;
                let model = (!settled.model.trim().is_empty()).then_some(settled.model);
                let effort = options
                    .get(opensecond_core::providers::models::REASONING)
                    .cloned();
                (model, effort)
            }
            Some(primary) => {
                tracing::warn!(
                    %agent,
                    driver = ?primary.driver,
                    model = %primary.model,
                    "agent brain targets a non-Claude driver while running on server-side ClaudeAssistant"
                );
                (None, None)
            }
            None => {
                let mut options = brain.options.clone();
                if event && brain.low_effort_events {
                    let now = options
                        .get(opensecond_core::providers::models::REASONING)
                        .map(String::as_str);
                    if now != Some("minimal") {
                        options.insert(
                            opensecond_core::providers::models::REASONING.to_owned(),
                            "low".to_owned(),
                        );
                    }
                }
                let effort = options
                    .get(opensecond_core::providers::models::REASONING)
                    .cloned();
                (None, effort)
            }
        };
        Ok(Some(BrainClaudeFallback {
            model,
            effort,
            mode: brain.mode,
        }))
    }

    /// Resolves compute target, directive, and swarm budget for a bounded task worker.
    ///
    /// # Errors
    ///
    /// [`ComputeError`] when configured Space policies or grants refuse routing, or DB fails.
    pub async fn resolve_task_worker(
        &self,
        ask: WorkerComputeAsk<'_>,
    ) -> Result<Option<ResolvedWorker>, ComputeError> {
        let space_id = self.task_space_id(ask.task).await?;
        let actor = ActorKind::TaskWorker {
            profile: ask.profile,
            task_id: ask.task.id.get(),
        };
        let policy = match self.resolve_policy_for_actor(space_id, &actor, None).await {
            Ok(policy) => policy,
            Err(ComputeError::NotFound(_)) => {
                let inventory = self.collect_inventory().await?;
                let hint = ask
                    .work
                    .as_ref()
                    .and_then(WorkResolution::target)
                    .map(|work| work.target.clone())
                    .or_else(|| {
                        ask.task
                            .model
                            .as_deref()
                            .and_then(|m| self.target_for_model_hint_public(m, &inventory))
                    });
                let Some(policy) = self.build_policy_from_inventory(
                    "ephemeral-worker",
                    "Ephemeral Worker",
                    hint,
                    &inventory,
                ) else {
                    return Ok(None);
                };
                policy
            }
            Err(other) => return Err(other),
        };
        let policy = match ask.work {
            Some(WorkResolution::Target(work)) => {
                roles::preferring(work.target, policy, work.strict_provider)
            }
            Some(WorkResolution::LockedDriver { driver }) => {
                let locked = roles::restrict_driver(policy, driver);
                if locked.tiers.is_empty() {
                    return Err(ComputeError::Routing(
                        RoutingError::NoPermittedTargetsInSpace {
                            space_id: space_id.get(),
                        },
                    ));
                }
                locked
            }
            Some(WorkResolution::PolicyDefault) | None => policy,
        };
        let grants = self.effective_grants_for_space(space_id).await?;
        let now = self.parts.clock.now();
        let snapshots = self
            .hydrate_snapshots(now, policy.max_cooldown_ms, true)
            .await?;
        let compute_req = ComputeRequest {
            space_id: space_id.get(),
            actor: actor.clone(),
            policy: policy.clone(),
            grants,
            snapshots,
            current_target: None,
            exclude_targets: ask.exclude_targets,
            prefer_low_cost: false,
            swarm_demand: ask.swarm_demand,
            swarm_caps: ask.swarm_caps,
            hysteresis: HysteresisConfig::default(),
            now_ms: now.as_millisecond(),
        };
        let mut decision = select_compute(&compute_req)?;
        if decision.selected.driver == DriverKind::Acp {
            let listed = self.acp_ids(&decision.selected).await?;
            let mut options = decision.selected.options.clone();
            roles::settle(&mut decision.selected, &mut options, false, &listed);
            decision.selected.options = options;
        }
        let swarm_budget = decision
            .swarm
            .as_ref()
            .map(|sw| SwarmBudget::from_decision(sw, ask.swarm_caps.max_run_tokens));
        let swarm_reason = decision.swarm.as_ref().map(|sw| sw.reason.clone());
        let directive = ComputeDirective {
            directive_id: self.next_directive_id(),
            space_id: space_id.get(),
            actor,
            target: decision.selected.clone(),
            fence_token: ask.fence_token,
            swarm_budget: swarm_budget.clone(),
            strict_directive: true,
        };
        Ok(Some(ResolvedWorker {
            space_id,
            profile: ask.profile,
            policy,
            decision,
            directive,
            swarm_budget,
            swarm_reason,
        }))
    }

    /// Reads the per-room compute override for `room_id`, if any.
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`].
    pub async fn get_room_override(
        &self,
        room_id: RoomId,
    ) -> Result<Option<RoomComputeOverride>, ComputeError> {
        Ok(self.parts.db.compute().get_room_override(room_id).await?)
    }

    /// Lists all persisted per-room compute overrides.
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`].
    pub async fn list_room_overrides(&self) -> Result<Vec<RoomComputeOverride>, ComputeError> {
        Ok(self.parts.db.compute().list_room_overrides().await?)
    }

    /// Clears any persisted per-room compute override for `room_id`.
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`].
    pub async fn clear_room_chat_override(&self, room_id: RoomId) -> Result<bool, ComputeError> {
        Ok(self.parts.db.compute().clear_room_override(room_id).await?)
    }

    /// Updates a room's chat compute selection.
    ///
    /// For [`RoomId::MAIN`], persists the selection on `agent:main`'s Brain and Space chat policy
    /// (and clears any stale `MAIN` row override so Main never drifts from `agent:main` Brain).
    /// For every other room, persists a per-room [`RoomComputeOverride`] without mutating
    /// `agent_brains` or the Space's `default_chat_policy_id` / `worker_policies`.
    ///
    /// # Errors
    ///
    /// [`ComputeError::SpaceComputeDenied`] when `explicit_grants` forbids `(device, instanceId)`,
    /// or [`ComputeError::Database`] if persistence fails.
    pub async fn set_room_chat_target(
        &self,
        room_id: RoomId,
        target: ComputeTarget,
        options: BTreeMap<String, String>,
        mode: Option<RuntimeMode>,
    ) -> Result<(), ComputeError> {
        let space_id = self.room_space_id(room_id).await?;
        let now = self.parts.clock.now();

        if room_id != RoomId::MAIN {
            return self
                .set_room_override_target(room_id, space_id, target, options, mode, now)
                .await;
        }

        let agent = self
            .parts
            .db
            .agents()
            .by_dm_room(room_id)
            .await?
            .unwrap_or_else(opensecond_core::agents::Agent::main);
        let inventory = self.collect_inventory().await?;

        let existing = self.parts.db.compute().get_brain(agent.id.as_str()).await?;
        let policy_id = existing
            .as_ref()
            .and_then(|b| b.policy_id.clone())
            .unwrap_or_else(|| {
                if space_id == SpaceId::PERSONAL {
                    PERSONAL_CHAT_POLICY_ID.to_owned()
                } else {
                    format!("space-{}-chat", space_id.get())
                }
            });

        if let Some(policy) = self.build_policy_from_inventory(
            &policy_id,
            "Chat Policy",
            Some(target.clone()),
            &inventory,
        ) {
            self.parts.db.compute().upsert_policy(&policy, now).await?;
        }

        let space_cfg = self.parts.db.compute().get_space_config(space_id).await?;
        let mut grants = self.parts.db.compute().list_space_grants(space_id).await?;
        if !grants
            .iter()
            .any(|g| g.device == target.device && g.instance_id == target.instance_id)
        {
            grants.push(SpaceComputeGrant {
                space_id: space_id.get(),
                device: target.device.clone(),
                instance_id: target.instance_id.clone(),
            });
        }
        let workers = space_cfg
            .as_ref()
            .map_or_default(|c| c.worker_policies.clone());
        let explicit = space_cfg.is_some_and(|c| c.explicit_grants);
        self.parts
            .db
            .compute()
            .set_space_config(space_id, Some(&policy_id), &workers, &grants, explicit, now)
            .await?;

        let mut preferred_accounts = existing
            .as_ref()
            .map_or_default(|b| b.preferred_accounts.clone());
        let entry = AgentPreferredAccount {
            space_id,
            driver: target.driver,
            device: Some(target.device.clone()),
            instance_id: Some(target.instance_id.clone()),
        };
        if let Some(pos) = preferred_accounts
            .iter()
            .position(|p| p.space_id == space_id && p.driver == target.driver)
        {
            preferred_accounts[pos] = entry;
        } else {
            preferred_accounts.push(entry);
        }
        let mut target_with_opts = target;
        target_with_opts.options.clone_from(&options);
        let brain = AgentBrain {
            agent_id: agent.id.as_str().to_owned(),
            primary: Some(target_with_opts),
            policy_id: Some(policy_id),
            options,
            work: existing.as_ref().and_then(|b| b.work.clone()),
            work_options: existing.as_ref().map_or_default(|b| b.work_options.clone()),
            low_effort_events: existing.as_ref().is_some_and(|b| b.low_effort_events),
            strict_provider: existing.is_some_and(|b| b.strict_provider),
            preferred_accounts,
            mode,
            updated_at: None,
        };
        self.parts.db.compute().set_brain(&brain, now).await?;
        let _ = self
            .parts
            .db
            .compute()
            .clear_room_override(RoomId::MAIN)
            .await?;
        Ok(())
    }

    async fn set_room_override_target(
        &self,
        room_id: RoomId,
        space_id: SpaceId,
        mut target: ComputeTarget,
        options: BTreeMap<String, String>,
        mode: Option<RuntimeMode>,
        now: Timestamp,
    ) -> Result<(), ComputeError> {
        let space_cfg = self.parts.db.compute().get_space_config(space_id).await?;
        let explicit = space_cfg.is_some_and(|c| c.explicit_grants);
        let grants = self.parts.db.compute().list_space_grants(space_id).await?;
        let granted = grants
            .iter()
            .any(|g| g.device == target.device && g.instance_id == target.instance_id);
        if !granted {
            if explicit {
                return Err(ComputeError::SpaceComputeDenied(format!(
                    "Target {}/{} does not have a compute grant in Space {}.",
                    target.device,
                    target.instance_id,
                    space_id.get()
                )));
            }
            self.parts
                .db
                .compute()
                .add_space_grant(space_id, &target.device, &target.instance_id, now)
                .await?;
        }
        target.options.clone_from(&options);
        let override_row = RoomComputeOverride {
            room_id,
            target,
            options,
            mode,
            updated_at: Some(now),
        };
        let _ = self
            .parts
            .db
            .compute()
            .set_room_override(&override_row, now)
            .await?;
        Ok(())
    }

    /// Reads the primary compute target bound to Personal Space coding tasks, if any.
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`].
    pub async fn personal_coding_primary(&self) -> Result<Option<ComputeTarget>, ComputeError> {
        let cfg = self
            .parts
            .db
            .compute()
            .get_space_config(SpaceId::PERSONAL)
            .await?;
        let policy_id = cfg
            .as_ref()
            .and_then(|c| c.worker_policies.get(&WorkerProfile::Coding))
            .map_or(PERSONAL_CODING_POLICY_ID, String::as_str);
        let policy = self.parts.db.compute().get_policy(policy_id).await?;
        Ok(policy.and_then(|p| {
            p.policy
                .tiers
                .into_iter()
                .min_by_key(|t| t.priority)
                .map(|t| t.target)
        }))
    }

    /// Updates Personal Space `Coding` worker policy from a legacy default-tasks selection.
    ///
    /// # Errors
    ///
    /// [`ComputeError`] if persistence fails.
    pub async fn set_personal_coding_default(
        &self,
        target: Option<ComputeTarget>,
    ) -> Result<(), ComputeError> {
        let now = self.parts.clock.now();
        let cfg = self
            .parts
            .db
            .compute()
            .get_space_config(SpaceId::PERSONAL)
            .await?;
        let mut workers = cfg.as_ref().map_or_default(|c| c.worker_policies.clone());
        let default_chat = cfg.as_ref().and_then(|c| c.default_chat_policy_id.clone());
        let explicit = cfg.is_some_and(|c| c.explicit_grants);

        let Some(target) = target else {
            let grants = self
                .parts
                .db
                .compute()
                .list_space_grants(SpaceId::PERSONAL)
                .await?;
            workers.remove(&WorkerProfile::Coding);
            self.parts
                .db
                .compute()
                .set_space_config(
                    SpaceId::PERSONAL,
                    default_chat.as_deref(),
                    &workers,
                    &grants,
                    explicit,
                    now,
                )
                .await?;
            return Ok(());
        };

        let inventory = self.collect_inventory().await?;
        let mut grants = self
            .parts
            .db
            .compute()
            .list_space_grants(SpaceId::PERSONAL)
            .await?;
        if !explicit
            && !grants
                .iter()
                .any(|g| g.device == target.device && g.instance_id == target.instance_id)
        {
            grants.push(SpaceComputeGrant {
                space_id: SpaceId::PERSONAL.get(),
                device: target.device.clone(),
                instance_id: target.instance_id.clone(),
            });
        }
        let policy = self
            .build_policy_from_inventory(
                PERSONAL_CODING_POLICY_ID,
                "Personal Coding",
                Some(target.clone()),
                &inventory,
            )
            .unwrap_or_else(|| ComputePolicy {
                id: PERSONAL_CODING_POLICY_ID.to_owned(),
                label: "Personal Coding".to_owned(),
                tiers: vec![PolicyTier {
                    priority: 0,
                    target: target.clone(),
                    opt_in_only: false,
                }],
                max_cooldown_ms: DEFAULT_MAX_COOLDOWN_MS,
                allow_cross_provider_handoff: true,
            });
        self.parts.db.compute().upsert_policy(&policy, now).await?;
        workers.insert(WorkerProfile::Coding, PERSONAL_CODING_POLICY_ID.to_owned());
        self.parts
            .db
            .compute()
            .set_space_config(
                SpaceId::PERSONAL,
                default_chat.as_deref(),
                &workers,
                &grants,
                explicit,
                now,
            )
            .await?;
        Ok(())
    }

    /// Transitions `(device, instance_id)` hysteresis state after a quota/rate-limit hit and
    /// persists the result to `compute_target_health`.
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`] if reading or persisting state fails.
    pub async fn record_quota_hit(
        &self,
        device: &str,
        instance_id: &str,
        hit: &QuotaHit,
        max_cooldown_ms: i64,
    ) -> Result<AccountHealthState, ComputeError> {
        let now = self.parts.clock.now();
        let now_ms = now.as_millisecond();
        let current = self
            .parts
            .db
            .compute()
            .get_target_health(device, instance_id)
            .await?
            .unwrap_or(AccountHealthState::Healthy);
        let usage_snap = self
            .snapshot_for(device, instance_id, now_ms, current.clone())
            .await?;
        let next = advance_health_state_with_cap(
            &current,
            &usage_snap,
            Some(hit),
            &HysteresisConfig::default(),
            now_ms,
            max_cooldown_ms.max(1),
        );
        self.parts
            .db
            .compute()
            .set_target_health(device, instance_id, &next, now)
            .await?;
        Ok(next)
    }

    /// Builds a target from a UI `ModelSelection` and current inventory (`device` defaulted when
    /// uniquely identified).
    ///
    /// # Errors
    ///
    /// [`ComputeError`] when reading inventory fails.
    pub async fn target_from_picker_selection(
        &self,
        instance_id: &str,
        device: Option<&str>,
        model: &str,
        options: BTreeMap<String, String>,
    ) -> Result<Option<ComputeTarget>, ComputeError> {
        let inventory = self.collect_inventory().await?;
        let matched = if let Some(dev) = device {
            inventory
                .iter()
                .find(|item| item.device == dev && item.instance_id == instance_id)
        } else {
            inventory
                .iter()
                .find(|item| item.instance_id == instance_id)
        };
        Ok(matched.map(|item| item.to_target(Some(model), options)))
    }

    async fn agent_home_space(&self, agent_id: &str) -> Result<SpaceId, ComputeError> {
        if agent_id == AgentId::MAIN.as_str() {
            return Ok(SpaceId::PERSONAL);
        }
        let parsed = AgentId::parse(agent_id)
            .map_err(|err| ComputeError::NotFound(format!("Unknown agent `{agent_id}`: {err}")))?;
        let Some(agent) = self.parts.db.agents().get(&parsed).await? else {
            return Err(ComputeError::NotFound(format!(
                "Agent `{agent_id}` was not found."
            )));
        };
        Ok(agent.home_space)
    }

    async fn room_space_id(&self, room_id: RoomId) -> Result<SpaceId, ComputeError> {
        if let Some(meta) = self.parts.db.scopes().meta(room_id).await? {
            return Ok(meta.space);
        }
        Ok(self
            .parts
            .db
            .tasks()
            .space_of_room(room_id)
            .await?
            .unwrap_or(SpaceId::PERSONAL))
    }

    pub(crate) async fn task_space_id(&self, task: &Task) -> Result<SpaceId, ComputeError> {
        if let Some(space) = task.space {
            return Ok(space);
        }
        if let Some(room) = task.room {
            return self.room_space_id(room).await;
        }
        Ok(SpaceId::PERSONAL)
    }

    async fn ensure_target_permitted_in_space(
        &self,
        space_id: SpaceId,
        target: &ComputeTarget,
    ) -> Result<(), ComputeError> {
        let grants = self.effective_grants_for_space(space_id).await?;
        let granted = grants
            .iter()
            .any(|g| g.device == target.device && g.instance_id == target.instance_id);
        if !granted {
            return Err(ComputeError::SpaceComputeDenied(format!(
                "Target {}/{} does not have a compute grant in Space {}.",
                target.device,
                target.instance_id,
                space_id.get()
            )));
        }
        Ok(())
    }

    async fn resolve_policy_for_actor(
        &self,
        space_id: SpaceId,
        actor: &ActorKind,
        explicit_policy_id: Option<&str>,
    ) -> Result<ComputePolicy, ComputeError> {
        if let Some(id) = explicit_policy_id.map(str::trim).filter(|s| !s.is_empty()) {
            return self
                .parts
                .db
                .compute()
                .get_policy(id)
                .await?
                .map(|s| s.policy)
                .ok_or_else(|| {
                    ComputeError::NotFound(format!("Compute policy `{id}` was not found."))
                });
        }

        let space_cfg = self.parts.db.compute().get_space_config(space_id).await?;
        match actor {
            ActorKind::TeamLead { agent_id } => {
                let brain = self.parts.db.compute().get_brain(agent_id).await?;
                if let Some(brain) = brain {
                    return self.policy_from_brain(&brain, space_cfg.as_ref()).await;
                }
                if let Some(chat_id) = space_cfg
                    .as_ref()
                    .and_then(|c| c.default_chat_policy_id.as_deref())
                {
                    return self
                        .parts
                        .db
                        .compute()
                        .get_policy(chat_id)
                        .await?
                        .map(|s| s.policy)
                        .ok_or_else(|| {
                            ComputeError::NotFound(format!(
                                "Compute policy `{chat_id}` was not found."
                            ))
                        });
                }
                Err(ComputeError::NotFound(format!(
                    "No Brain or default chat policy configured for agent `{agent_id}`."
                )))
            }
            ActorKind::TaskWorker { profile, .. } => {
                let policy_id = space_cfg
                    .as_ref()
                    .and_then(|c| c.worker_policies.get(profile))
                    .or_else(|| {
                        space_cfg
                            .as_ref()
                            .and_then(|c| c.worker_policies.get(&WorkerProfile::Coding))
                    })
                    .or_else(|| {
                        space_cfg
                            .as_ref()
                            .and_then(|c| c.default_chat_policy_id.as_ref())
                    });
                let Some(policy_id) = policy_id else {
                    return Err(ComputeError::NotFound(format!(
                        "No compute policy configured for {:?} in Space {}.",
                        profile,
                        space_id.get()
                    )));
                };
                self.parts
                    .db
                    .compute()
                    .get_policy(policy_id)
                    .await?
                    .map(|s| s.policy)
                    .ok_or_else(|| {
                        ComputeError::NotFound(format!(
                            "Compute policy `{policy_id}` was not found."
                        ))
                    })
            }
        }
    }

    async fn policy_from_brain(
        &self,
        brain: &AgentBrain,
        space_cfg: Option<&opensecond_core::compute::SpaceComputeConfig>,
    ) -> Result<ComputePolicy, ComputeError> {
        let base_id = brain
            .policy_id
            .as_deref()
            .or_else(|| space_cfg.and_then(|c| c.default_chat_policy_id.as_deref()));
        let base = match base_id {
            Some(id) => self
                .parts
                .db
                .compute()
                .get_policy(id)
                .await?
                .map(|s| s.policy),
            None => None,
        };
        match (brain.primary.clone(), base) {
            (Some(primary), Some(base)) => {
                Ok(roles::preferring(primary, base, brain.strict_provider))
            }
            (Some(primary), None) => Ok(ComputePolicy {
                id: format!("brain:{}", brain.agent_id),
                label: format!("Agent {} Brain", brain.agent_id),
                tiers: vec![PolicyTier {
                    priority: 0,
                    target: primary,
                    opt_in_only: false,
                }],
                max_cooldown_ms: DEFAULT_MAX_COOLDOWN_MS,
                allow_cross_provider_handoff: !brain.strict_provider,
            }),
            (None, Some(base)) => Ok(base),
            (None, None) => Err(ComputeError::NotFound(format!(
                "Agent `{}` Brain has no primary target or policy.",
                brain.agent_id
            ))),
        }
    }

    pub(crate) async fn effective_grants_for_space(
        &self,
        space_id: SpaceId,
    ) -> Result<Vec<SpaceComputeGrant>, ComputeError> {
        let cfg = self.parts.db.compute().get_space_config(space_id).await?;
        let explicit = cfg.is_some_and(|c| c.explicit_grants);
        let stored_grants = self.parts.db.compute().list_space_grants(space_id).await?;
        let bindings = self.parts.db.connections().bindings().await?;
        let access = SpaceAccess::new().map_err(|e| ComputeError::Invalid(e.to_string()))?;
        let (tuples, bound) =
            SpaceAccess::hydrate(&bindings).map_err(|e| ComputeError::Invalid(e.to_string()))?;

        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for g in stored_grants {
            let obj = Source::Provider {
                device: g.device.clone(),
                instance: g.instance_id.clone(),
            }
            .object();
            if bound.contains(&obj)
                && !access
                    .usable_from(&tuples, &bound, &obj, space_id)
                    .unwrap_or(false)
            {
                continue;
            }
            if seen.insert((g.device.clone(), g.instance_id.clone())) {
                out.push(g);
            }
        }

        if !explicit {
            let inventory = self.collect_inventory().await?;
            for item in inventory.into_iter().filter(|i| i.enabled) {
                if !seen.insert((item.device.clone(), item.instance_id.clone())) {
                    continue;
                }
                let obj = Source::Provider {
                    device: item.device.clone(),
                    instance: item.instance_id.clone(),
                }
                .object();
                let allowed = if bound.contains(&obj) {
                    access
                        .usable_from(&tuples, &bound, &obj, space_id)
                        .unwrap_or(false)
                } else {
                    space_id == SpaceId::PERSONAL
                };
                if allowed {
                    out.push(SpaceComputeGrant {
                        space_id: space_id.get(),
                        device: item.device,
                        instance_id: item.instance_id,
                    });
                }
            }
        }
        Ok(out)
    }

    pub(crate) async fn hydrate_snapshots(
        &self,
        now: Timestamp,
        max_cooldown_ms: i64,
        persist: bool,
    ) -> Result<Vec<TargetUsageSnapshot>, ComputeError> {
        let now_ms = now.as_millisecond();
        let inventory = self.collect_inventory().await?;
        let persisted_health: BTreeMap<(String, String), AccountHealthState> = self
            .parts
            .db
            .compute()
            .list_target_health()
            .await?
            .into_iter()
            .collect();
        let active_counts = self.lock_sessions().clone();
        let hysteresis = HysteresisConfig::default();
        let mut snapshots = Vec::with_capacity(inventory.len());

        for item in inventory {
            let key = (item.device.clone(), item.instance_id.clone());
            let active = active_counts.get(&key).copied().unwrap_or(0);
            let stored = persisted_health
                .get(&key)
                .cloned()
                .unwrap_or(AccountHealthState::Healthy);
            let initial = if !item.enabled || !item.logged_in {
                AccountHealthState::Unavailable {
                    reason: if item.enabled {
                        "signed out".to_owned()
                    } else {
                        "disabled".to_owned()
                    },
                }
            } else {
                stored.clone()
            };
            let mut snap = snapshot_from_inventory(&item, active, initial.clone());
            if !matches!(snap.health, AccountHealthState::Unavailable { .. }) {
                let live_hit = item
                    .limited_until
                    .filter(|until| *until > now)
                    .map(|until| QuotaHit {
                        kind: "rate_limit".to_owned(),
                        retry_after_ms: None,
                        reset_at_ms: Some(until.as_millisecond()),
                        message: "active limit window".to_owned(),
                    });
                let trigger = live_hit.as_ref().filter(|_| {
                    matches!(
                        stored,
                        AccountHealthState::Healthy | AccountHealthState::Draining { .. }
                    )
                });
                let next = advance_health_state_with_cap(
                    &stored,
                    &snap,
                    trigger,
                    &hysteresis,
                    now_ms,
                    max_cooldown_ms.max(1),
                );
                if persist && next != stored {
                    self.parts
                        .db
                        .compute()
                        .set_target_health(&item.device, &item.instance_id, &next, now)
                        .await?;
                }
                snap.health = next;
            }
            snapshots.push(snap);
        }
        Ok(snapshots)
    }

    async fn snapshot_for(
        &self,
        device: &str,
        instance_id: &str,
        _now_ms: i64,
        health: AccountHealthState,
    ) -> Result<TargetUsageSnapshot, ComputeError> {
        let inventory = self.collect_inventory().await?;
        let active = self
            .lock_sessions()
            .get(&(device.to_owned(), instance_id.to_owned()))
            .copied()
            .unwrap_or(0);
        if let Some(item) = inventory
            .into_iter()
            .find(|i| i.device == device && i.instance_id == instance_id)
        {
            return Ok(snapshot_from_inventory(&item, active, health));
        }
        Ok(TargetUsageSnapshot {
            device: device.to_owned(),
            instance_id: instance_id.to_owned(),
            used_5h_pct: None,
            used_7d_pct: None,
            resets_5h_ms: None,
            resets_7d_ms: None,
            active_sessions: active,
            health,
        })
    }

    pub(crate) async fn collect_inventory(&self) -> Result<Vec<InventoryItem>, ComputeError> {
        let usage_store = self.parts.db.usage();
        let (page, usage_rows) =
            tokio::join!(Box::pin(self.parts.providers.page_raw()), usage_store.all());
        let usage_rows = usage_rows?;
        let mut items: Vec<InventoryItem> = Vec::with_capacity(page.instances.len());
        let mut seen = BTreeSet::new();

        for inst in page.instances {
            seen.insert((inst.device.clone(), inst.id.clone()));
            let core_driver = CoreDriverKind::from(inst.driver.as_str());
            let driver = driver_to_compute(&core_driver);
            let models = models_from_config(&inst.config, &core_driver);
            let is_local = is_local_instance(&core_driver, &inst.config);
            let cost_class = cost_class_for(driver, is_local);
            let usage = usage_rows
                .iter()
                .find(|u| u.machine == inst.device && u.id == inst.id);
            let pool_limited = inst
                .limited_until
                .as_ref()
                .and_then(|raw| raw.as_str().parse::<Timestamp>().ok());
            let usage_limited = usage.and_then(|u| u.limited_until);
            let limited_until = match (pool_limited, usage_limited) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
            items.push(InventoryItem {
                device: inst.device,
                instance_id: inst.id,
                driver,
                continuation_family: inst.continuation_family,
                models,
                enabled: inst.enabled,
                logged_in: usage.is_none_or(|u| u.logged_in),
                opt_in: inst.opt_in,
                cost_class,
                supports_native_swarm: matches!(driver, DriverKind::Claude),
                used_5h: inst.used_5h,
                used_7d: inst.used_7d,
                resets_5h: usage.and_then(|u| u.resets5h),
                resets_7d: usage.and_then(|u| u.resets7d),
                limited_until,
            });
        }

        for u in usage_rows {
            if !seen.insert((u.machine.clone(), u.id.clone())) {
                continue;
            }
            let core_driver = CoreDriverKind::from(u.provider.as_str());
            let driver = driver_to_compute(&core_driver);
            let family = match driver {
                DriverKind::Claude | DriverKind::Http => "claude".to_owned(),
                DriverKind::Codex => "codex:~/.codex".to_owned(),
                DriverKind::OpenCode => "opencode:local".to_owned(),
                DriverKind::Acp => format!("acp:{}", u.id),
            };
            items.push(InventoryItem {
                device: u.machine,
                instance_id: u.id,
                driver,
                continuation_family: family,
                models: Vec::new(),
                enabled: u.enabled,
                logged_in: u.logged_in,
                opt_in: u.opt_in,
                cost_class: cost_class_for(driver, false),
                supports_native_swarm: matches!(driver, DriverKind::Claude),
                used_5h: u.used5h,
                used_7d: u.used7d,
                resets_5h: u.resets5h,
                resets_7d: u.resets7d,
                limited_until: u.limited_until,
            });
        }

        Ok(items)
    }

    pub(crate) fn find_target_by_instance(
        &self,
        instance_id: &str,
        inventory: &[InventoryItem],
    ) -> Option<ComputeTarget> {
        let _ = self;
        inventory
            .iter()
            .find(|i| i.instance_id == instance_id)
            .map(|i| i.to_target(None, BTreeMap::new()))
    }

    pub(crate) fn find_target_with_model(
        &self,
        device: &str,
        instance_id: &str,
        model: Option<&str>,
        inventory: &[InventoryItem],
    ) -> Option<ComputeTarget> {
        let _ = self;
        inventory
            .iter()
            .find(|i| i.device == device && i.instance_id == instance_id)
            .map(|i| i.to_target(model, BTreeMap::new()))
    }

    pub(crate) fn synthesized_target(
        &self,
        device: &str,
        instance_id: &str,
        driver: DriverKind,
        model: &str,
        options: BTreeMap<String, String>,
    ) -> ComputeTarget {
        let _ = self;
        let family = match driver {
            DriverKind::Claude | DriverKind::Http => "claude".to_owned(),
            DriverKind::Codex => "codex:~/.codex".to_owned(),
            DriverKind::OpenCode => "opencode:local".to_owned(),
            DriverKind::Acp => format!("acp:{instance_id}"),
        };
        ComputeTarget {
            device: device.to_owned(),
            instance_id: instance_id.to_owned(),
            driver,
            continuation_family: family,
            model: model.to_owned(),
            options,
            cost_class: cost_class_for(driver, false),
            supports_native_swarm: matches!(driver, DriverKind::Claude),
            supports_guarded_gate: true,
        }
    }

    fn target_for_model_hint_public(
        &self,
        model: &str,
        inventory: &[InventoryItem],
    ) -> Option<ComputeTarget> {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            return None;
        }
        let _ = self;
        let driver = if trimmed.starts_with("gemini") {
            DriverKind::Acp
        } else if trimmed.starts_with("gpt") || trimmed.starts_with('o') {
            DriverKind::Codex
        } else if trimmed.contains('/') {
            DriverKind::OpenCode
        } else {
            DriverKind::Claude
        };
        inventory
            .iter()
            .find(|i| i.enabled && i.driver == driver)
            .or_else(|| inventory.iter().find(|i| i.enabled))
            .map(|i| i.to_target(Some(trimmed), BTreeMap::new()))
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "usage percentage stays cleanly within 0.0..=100.0 f32 range"
)]
fn snapshot_from_inventory(
    item: &InventoryItem,
    active_sessions: u32,
    health: AccountHealthState,
) -> TargetUsageSnapshot {
    TargetUsageSnapshot {
        device: item.device.clone(),
        instance_id: item.instance_id.clone(),
        used_5h_pct: item.used_5h.map(|v| v as f32),
        used_7d_pct: item.used_7d.map(|v| v as f32),
        resets_5h_ms: item.resets_5h.map(Timestamp::as_millisecond),
        resets_7d_ms: item.resets_7d.map(Timestamp::as_millisecond),
        active_sessions,
        health,
    }
}

fn cost_class_for(driver: DriverKind, local: bool) -> CostClass {
    match driver {
        DriverKind::OpenCode | DriverKind::Http if local => CostClass::LocalFree,
        DriverKind::Http => CostClass::MeteredApi,
        DriverKind::Claude | DriverKind::Acp | DriverKind::Codex | DriverKind::OpenCode => {
            CostClass::IncludedQuota
        }
    }
}

fn is_local_instance(driver: &CoreDriverKind, config: &BTreeMap<String, ConfigValue>) -> bool {
    let url = match driver {
        CoreDriverKind::OpenCode => config.get("serverUrl"),
        CoreDriverKind::Http => config.get("baseUrl"),
        _ => None,
    };
    let Some(ConfigValue::Text(raw)) = url else {
        return matches!(driver, CoreDriverKind::OpenCode);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return matches!(driver, CoreDriverKind::OpenCode);
    }
    url::Url::parse(trimmed).is_ok_and(|parsed| {
        matches!(
            parsed.host_str(),
            Some("localhost" | "127.0.0.1" | "::1" | "[::1]" | "0.0.0.0")
        )
    })
}

fn apply_preferred_tiers(
    mut base: ComputePolicy,
    preferred: Option<(&str, &str)>,
    permitted_same_driver: &[ComputeTarget],
    strict_provider: bool,
    primary_driver: DriverKind,
) -> ComputePolicy {
    let mut tiers = Vec::new();
    let mut seen = BTreeSet::new();
    let mut next_priority: u16 = 0;

    if let Some((pref_dev, pref_inst)) = preferred
        && let Some(first) = permitted_same_driver
            .iter()
            .find(|t| t.device == pref_dev && t.instance_id == pref_inst)
    {
        seen.insert((first.device.clone(), first.instance_id.clone()));
        tiers.push(PolicyTier {
            priority: 0,
            target: first.clone(),
            opt_in_only: false,
        });
        next_priority = 1;
    }

    let same_tier_priority = if preferred.is_some() {
        next_priority
    } else {
        0
    };
    let mut added_same = false;
    for target in permitted_same_driver {
        if seen.insert((target.device.clone(), target.instance_id.clone())) {
            tiers.push(PolicyTier {
                priority: same_tier_priority,
                target: target.clone(),
                opt_in_only: false,
            });
            added_same = true;
        }
    }
    if added_same {
        next_priority = same_tier_priority.saturating_add(1);
    }

    for tier in base.tiers {
        if strict_provider && tier.target.driver != primary_driver {
            continue;
        }
        if seen.insert((tier.target.device.clone(), tier.target.instance_id.clone())) {
            tiers.push(PolicyTier {
                priority: next_priority,
                target: tier.target,
                opt_in_only: tier.opt_in_only,
            });
            next_priority = next_priority.saturating_add(1);
        }
    }

    if strict_provider {
        base.allow_cross_provider_handoff = false;
    }
    base.tiers = tiers;
    base
}

fn brain_claude_model(brain: Option<&AgentBrain>) -> Option<String> {
    brain?
        .primary
        .as_ref()
        .filter(|p| matches!(p.driver, DriverKind::Claude | DriverKind::Http))
        .map(|p| p.model.trim().to_owned())
        .filter(|m| !m.is_empty())
}

fn models_from_config(
    config: &BTreeMap<String, ConfigValue>,
    _driver: &CoreDriverKind,
) -> Vec<String> {
    if let Some(ConfigValue::List(list)) = config.get("models") {
        return list
            .iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
    }
    Vec::new()
}

fn drivers_match(expected: DriverKind, actual: DriverKind) -> bool {
    if matches!(expected, DriverKind::Claude | DriverKind::Http) {
        matches!(actual, DriverKind::Claude | DriverKind::Http)
    } else {
        actual == expected
    }
}

fn has_wildcard(text: &str) -> bool {
    text.contains('*') || text.contains('?')
}

fn validate_policy_id(raw: &str) -> Result<String, ComputeError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || has_wildcard(trimmed)
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(ComputeError::Invalid(format!(
            "Invalid compute policy id `{raw}`: use 1..64 ASCII letters, digits, '-' or '_'."
        )));
    }
    Ok(trimmed.to_owned())
}

fn slug_policy_id(label: &str) -> Result<String, ComputeError> {
    let mut slug = String::new();
    let mut prev_dash = true;
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && slug.len() < 60 {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        return Err(ComputeError::Invalid(
            "Policy label must contain at least one ASCII letter or digit.".to_owned(),
        ));
    }
    Ok(slug)
}

fn validate_target(target: &ComputeTarget) -> Result<(), ComputeError> {
    if has_wildcard(&target.device)
        || has_wildcard(&target.instance_id)
        || target.device.is_empty()
        || target.instance_id.is_empty()
        || target.model.is_empty()
        || target.continuation_family.is_empty()
    {
        return Err(ComputeError::Invalid(
            "Compute target fields must be non-blank and free of wildcards.".to_owned(),
        ));
    }
    Ok(())
}

fn validate_policy(policy: &ComputePolicy) -> Result<(), ComputeError> {
    if policy.label.is_empty() {
        return Err(ComputeError::Invalid(
            "Compute policy label must not be blank.".to_owned(),
        ));
    }
    if policy.tiers.is_empty() {
        return Err(ComputeError::Invalid(
            "Compute policy must include at least one tier.".to_owned(),
        ));
    }
    if !(1_000..=86_400_000).contains(&policy.max_cooldown_ms) {
        return Err(ComputeError::Invalid(
            "maxCooldownMs must be between 1000 and 86400000.".to_owned(),
        ));
    }
    for tier in &policy.tiers {
        validate_target(&tier.target)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use futures_util::future::BoxFuture;
    use opensecond_core::{OsRandom, RandomSource};
    use serde_json::{Value, json};

    use super::*;
    use crate::services::activity::ActivityLog;
    use crate::services::coding_app::NoCodingApp;
    use crate::services::plan::PlanService;
    use crate::services::pools::{LivePools, PoolParts};
    use crate::services::private::PrivatePaths;
    use crate::services::providers::ProviderParts;
    use crate::services::runner_api::{ByteStream, RunnerApi, RunnerError, Verb};
    use crate::services::runners::RunnerParts;
    use crate::services::tasks::{ArtifactFiles, NoWorkers, TaskParts, TaskService, Thumbnailer};
    use crate::services::threads::ThreadService;
    use crate::services::transfer::{Roots, TransferParts, TransferService};

    #[derive(Debug)]
    struct FixedClock(Timestamp);

    impl Clock for FixedClock {
        fn now(&self) -> Timestamp {
            self.0
        }
    }

    #[derive(Debug)]
    struct NoThumbs;

    impl Thumbnailer for NoThumbs {
        fn make<'a>(
            &'a self,
            _: &'a Path,
            _: &'a Path,
            _: bool,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Err("none".to_owned()) })
        }
    }

    #[derive(Debug)]
    struct EmptyRunner;

    impl RunnerApi for EmptyRunner {
        fn machines(&self) -> Vec<String> {
            Vec::new()
        }
        fn place(&self, machine: &str) -> String {
            machine.to_owned()
        }
        fn address(&self, _machine: &str) -> Option<String> {
            None
        }
        fn tokens(&self) -> BoxFuture<'_, BTreeMap<String, String>> {
            Box::pin(async { BTreeMap::new() })
        }
        fn call<'a>(
            &'a self,
            _machine: &'a str,
            _verb: Verb,
            _path: &'a str,
            _body: Option<Value>,
        ) -> BoxFuture<'a, Result<Value, RunnerError>> {
            Box::pin(async { Ok(json!({})) })
        }
        fn stream<'a>(
            &'a self,
            _machine: &'a str,
            _path: &'a str,
        ) -> BoxFuture<'a, Result<ByteStream, RunnerError>> {
            Box::pin(async { Err(RunnerError::Unknown("stub".to_owned())) })
        }
        fn upload<'a>(
            &'a self,
            _machine: &'a str,
            _path: &'a str,
            _file: &'a Path,
        ) -> BoxFuture<'a, Result<Value, RunnerError>> {
            Box::pin(async { Ok(json!({})) })
        }
        fn download<'a>(
            &'a self,
            _machine: &'a str,
            _path: &'a str,
            _file: &'a Path,
            _limit: u64,
        ) -> BoxFuture<'a, Result<u64, RunnerError>> {
            Box::pin(async { Ok(0) })
        }
        fn health<'a>(&'a self, _machine: &'a str) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    async fn setup_compute() -> (tempfile::TempDir, Database, ComputeService, Timestamp) {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_800_000_000).unwrap();
        let clock: Arc<dyn Clock> = Arc::new(FixedClock(now));
        let random: Arc<dyn RandomSource> = Arc::new(OsRandom);
        let api: Arc<dyn RunnerApi> = Arc::new(EmptyRunner);
        let activity = ActivityLog::new(db.clone(), Arc::clone(&clock));
        let threads = ThreadService::new(db.threads(), Arc::clone(&clock), Arc::new(NoCodingApp));
        let plan = PlanService::new(db.settings(), db.log(), Arc::clone(&clock));
        let tasks = TaskService::new(TaskParts {
            db: db.clone(),
            clock: Arc::clone(&clock),
            zone: jiff::tz::TimeZone::UTC,
            plan,
            activity: activity.clone(),
            files: ArtifactFiles::new(
                None,
                Path::new("/tmp"),
                PathBuf::from("/tmp/thumbs"),
                Arc::new(NoThumbs),
            ),
            workers: Arc::new(NoWorkers),
            task_plans: false,
            stall_after: jiff::SignedDuration::from_hours(1),
        });
        let transfer = TransferService::new(TransferParts {
            api: Arc::clone(&api),
            pulls: db.pulls(),
            activity: activity.clone(),
            roots: Roots {
                uploads: PathBuf::from("/tmp"),
                home: None,
                private: PrivatePaths::default(),
            },
            clock: Arc::clone(&clock),
            random: Arc::clone(&random),
        });
        let runners = RunnerService::new(RunnerParts {
            api,
            threads,
            store: db.threads(),
            usage: db.usage(),
            activity,
            transfer,
            clock: Arc::clone(&clock),
            tasks,
        });
        let make_providers = || {
            ProviderService::new(ProviderParts {
                runners: runners.clone(),
                settings: db.settings(),
                probe: Arc::new(crate::services::agent_provider::NoClaudeProbe),
                clock: Arc::clone(&clock),
                accounts: Vec::new(),
                usage: db.usage(),
                pools: db.pools(),
                live_pools: LivePools::new(),
                models: None,
            })
        };
        let pools = PoolService::new(PoolParts {
            pools: db.pools(),
            failover_events: db.failover_events(),
            usage: db.usage(),
            settings: db.settings(),
            log: db.log(),
            providers: make_providers(),
            live_pools: LivePools::new(),
            clock: Arc::clone(&clock),
        });
        let compute = ComputeService::new(ComputeParts {
            db: db.clone(),
            providers: make_providers(),
            runners,
            pools,
            clock,
        });
        (dir, db, compute, now)
    }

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
            continuation_family: format!("{driver:?}:{instance_id}"),
            model: model.to_owned(),
            options: BTreeMap::new(),
            cost_class: CostClass::IncludedQuota,
            supports_native_swarm: matches!(driver, DriverKind::Claude),
            supports_guarded_gate: true,
        }
    }

    #[test]
    fn drivers_match_pairs_claude_and_http_and_rejects_mismatches() {
        assert!(drivers_match(DriverKind::Claude, DriverKind::Claude));
        assert!(drivers_match(DriverKind::Claude, DriverKind::Http));
        assert!(drivers_match(DriverKind::Http, DriverKind::Claude));
        assert!(drivers_match(DriverKind::Http, DriverKind::Http));
        assert!(drivers_match(DriverKind::Codex, DriverKind::Codex));
        assert!(drivers_match(DriverKind::Acp, DriverKind::Acp));
        assert!(drivers_match(DriverKind::OpenCode, DriverKind::OpenCode));

        assert!(!drivers_match(DriverKind::Claude, DriverKind::Codex));
        assert!(!drivers_match(DriverKind::Codex, DriverKind::Claude));
        assert!(!drivers_match(DriverKind::Acp, DriverKind::Codex));
        assert!(!drivers_match(DriverKind::OpenCode, DriverKind::Http));
    }

    #[tokio::test]
    async fn set_room_chat_target_on_thread_does_not_mutate_main_brain_or_sibling() {
        let (_dir, db, compute, now) = setup_compute().await;
        let thread_a = db.rooms().create("Thread A", now).await.unwrap();
        let thread_b = db.rooms().create("Thread B", now).await.unwrap();

        let main_target = sample_target("server", "primary", DriverKind::Claude, "claude-sonnet-4");
        let main_opts = BTreeMap::from([(
            opensecond_core::providers::models::REASONING.to_owned(),
            "medium".to_owned(),
        )]);
        compute
            .set_room_chat_target(
                RoomId::MAIN,
                main_target.clone(),
                main_opts,
                Some(RuntimeMode::Supervised),
            )
            .await
            .unwrap();

        let thread_target = sample_target("macbook", "ollama", DriverKind::Http, "qwen2.5:32b");
        let thread_opts = BTreeMap::from([(
            opensecond_core::providers::models::REASONING.to_owned(),
            "high".to_owned(),
        )]);
        compute
            .set_room_chat_target(
                thread_a.id,
                thread_target,
                thread_opts,
                Some(RuntimeMode::AutoEdits),
            )
            .await
            .unwrap();

        let main_brain = db
            .compute()
            .get_brain(AgentId::MAIN.as_str())
            .await
            .unwrap()
            .unwrap();
        let primary = main_brain.primary.unwrap();
        assert_eq!(primary.device, main_target.device);
        assert_eq!(primary.instance_id, main_target.instance_id);
        assert_eq!(primary.model, main_target.model);
        assert_eq!(main_brain.mode, Some(RuntimeMode::Supervised));
        assert!(
            compute
                .get_room_override(RoomId::MAIN)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            compute
                .get_room_override(thread_b.id)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            compute
                .get_room_override(thread_a.id)
                .await
                .unwrap()
                .is_some()
        );

        let resolved_b = compute
            .resolve_room_chat(thread_b.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(resolved_b.decision.selected.device, "server");
        assert_eq!(resolved_b.decision.selected.instance_id, "primary");
        assert_eq!(resolved_b.decision.selected.model, "claude-sonnet-4");
        assert_eq!(
            resolved_b
                .options
                .get(opensecond_core::providers::models::REASONING)
                .map(String::as_str),
            Some("medium")
        );
        assert_eq!(resolved_b.mode, Some(RuntimeMode::Supervised));
    }

    #[tokio::test]
    async fn resolve_room_chat_prefers_thread_override_fields_over_default_brain() {
        let (_dir, db, compute, now) = setup_compute().await;
        let thread_a = db.rooms().create("Thread A", now).await.unwrap();
        let thread_b = db.rooms().create("Thread B", now).await.unwrap();

        let main_target = sample_target("server", "primary", DriverKind::Claude, "claude-sonnet-4");
        let main_opts = BTreeMap::from([(
            opensecond_core::providers::models::REASONING.to_owned(),
            "low".to_owned(),
        )]);
        compute
            .set_room_chat_target(
                RoomId::MAIN,
                main_target,
                main_opts,
                Some(RuntimeMode::Supervised),
            )
            .await
            .unwrap();

        let override_target = sample_target("macbook", "ollama", DriverKind::Http, "qwen2.5:32b");
        let override_opts = BTreeMap::from([(
            opensecond_core::providers::models::REASONING.to_owned(),
            "high".to_owned(),
        )]);
        compute
            .set_room_chat_target(
                thread_a.id,
                override_target,
                override_opts,
                Some(RuntimeMode::AutoEdits),
            )
            .await
            .unwrap();

        let resolved_a = compute
            .resolve_room_chat(thread_a.id)
            .await
            .unwrap()
            .unwrap();
        assert!(resolved_a.has_own_target);
        assert_eq!(resolved_a.decision.selected.device, "macbook");
        assert_eq!(resolved_a.decision.selected.instance_id, "ollama");
        assert_eq!(resolved_a.decision.selected.driver, DriverKind::Http);
        assert_eq!(resolved_a.decision.selected.model, "qwen2.5:32b");
        assert_eq!(
            resolved_a
                .options
                .get(opensecond_core::providers::models::REASONING)
                .map(String::as_str),
            Some("high")
        );
        assert_eq!(resolved_a.mode, Some(RuntimeMode::AutoEdits));

        let resolved_b = compute
            .resolve_room_chat(thread_b.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(resolved_b.decision.selected.device, "server");
        assert_eq!(resolved_b.decision.selected.instance_id, "primary");
        assert_eq!(resolved_b.decision.selected.model, "claude-sonnet-4");
        assert_eq!(resolved_b.mode, Some(RuntimeMode::Supervised));
    }
}
