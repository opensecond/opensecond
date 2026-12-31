//! Compute routing domain types and pure helpers backed by [`opensecond_compute`].
//!
//! All compute consumers — persistent Space-scoped Team Leads (`ActorKind::TeamLead`) and
//! stateless workload-profiled Task Workers (`ActorKind::TaskWorker`) — resolve through
//! [`opensecond_compute::select_compute`].

use std::collections::BTreeMap;
use std::fmt::Write as _;

pub use opensecond_compute::{
    AccountHealthState, ActorKind, AgentPrincipalKind, ComputeDecision, ComputeDirective,
    ComputePolicy, ComputeRequest, ComputeTarget, CostClass, DEFAULT_MAX_COOLDOWN_MS,
    DowngradeReason, DriverKind, GitWorktreeSnapshot, HandoffContext, HandoffDirective,
    HysteresisConfig, MAX_HANDOFF_CHARS, PlanStepSnapshot, PolicyTier, PoolHeadroomSummary,
    PrincipalKind, QuotaHit, RoutingError, SpaceComputeGrant, SwarmBudget, SwarmCaps,
    SwarmDecision, SwarmDemand, SwarmMode, TargetUsageSnapshot, WorkerProfile,
    advance_health_state, advance_health_state_with_cap, build_handoff_directive,
    decide_swarm_mode, effective_headroom_pct, effective_used_pct, scrub_secrets, select_compute,
};

use jiff::Timestamp;

use crate::guard::key_mask;
use crate::providers::{
    DriverKind as ProviderDriverKind, ProviderRecord, RuntimeMode, continuation_family,
};
use crate::{RoomId, SpaceId};

/// Per-Space preferred provider account for a Team Lead agent.
///
/// Leaving both `device` and `instance_id` as `None` explicitly selects Automatic balancing across
/// permitted accounts of `driver` in `space_id`. Setting both prefers that concrete account first,
/// failing over within `space_id` while unavailable and returning to it once it recovers.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct AgentPreferredAccount {
    /// Space identifier this preference applies to.
    #[cfg_attr(feature = "serde", serde(with = "space_id_serde"))]
    pub space_id: SpaceId,
    /// Compute driver (`claude`, `acp`, `codex`, `opencode`, `http`).
    pub driver: DriverKind,
    /// Preferred device (`"server"` or runner name); `None` means Automatic.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub device: Option<String>,
    /// Preferred account/instance identifier on `device`; `None` means Automatic.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub instance_id: Option<String>,
}

/// Persistent compute binding owned by a Team Lead agent.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct AgentBrain {
    /// Persistent agent identifier (`"main"`, `"eng-lead"`, etc.).
    pub agent_id: String,
    /// Optional explicit primary compute target bound to this agent.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub primary: Option<ComputeTarget>,
    /// Optional ordered fallback policy id evaluated after or instead of `primary`.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub policy_id: Option<String>,
    /// Driver-specific default options (for example `effort` or `thinking`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "BTreeMap::is_empty")
    )]
    pub options: BTreeMap<String, String>,
    /// Optional target of the threads and background task runs this agent starts; none leaves
    /// each to the Space's worker policy.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub work: Option<ComputeTarget>,
    /// Driver-specific default options of [`Self::work`].
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "BTreeMap::is_empty")
    )]
    pub work_options: BTreeMap<String, String>,
    /// Whether a turn the server's own event started runs at low effort.
    #[cfg_attr(feature = "serde", serde(default))]
    pub low_effort_events: bool,
    /// Whether turns, threads, and task runs for this agent stay locked to the configured target's driver.
    #[cfg_attr(feature = "serde", serde(default))]
    pub strict_provider: bool,
    /// Per-Space preferred accounts for this agent (one entry per `(space_id, driver)`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub preferred_accounts: Vec<AgentPreferredAccount>,
    /// Optional runtime access mode ceiling requested for this agent.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub mode: Option<RuntimeMode>,
    /// Last update timestamp in epoch milliseconds, if persisted.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub updated_at: Option<i64>,
}

impl AgentBrain {
    /// Returns this agent's explicit account preference for `(space_id, driver)`, if saved.
    #[must_use]
    pub fn preferred_account_for(
        &self,
        space_id: SpaceId,
        driver: DriverKind,
    ) -> Option<&AgentPreferredAccount> {
        self.preferred_accounts
            .iter()
            .find(|entry| entry.space_id == space_id && entry.driver == driver)
    }
}

/// Per-room compute override (`room_compute_overrides`) so switching model, device, effort,
/// or runtime mode inside a thread or channel never mutates global `agent_brains` or Space
/// chat policies.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct RoomComputeOverride {
    /// Target room id (`rooms.id`).
    #[cfg_attr(feature = "serde", serde(with = "room_id_serde"))]
    pub room_id: RoomId,
    /// Selected compute target (`device`, `instance_id`, `driver`, `model`, `options`).
    pub target: ComputeTarget,
    /// Selected per-room driver options (e.g., `reasoning` effort).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "BTreeMap::is_empty")
    )]
    pub options: BTreeMap<String, String>,
    /// Optional per-room runtime access mode override.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub mode: Option<RuntimeMode>,
    /// When this override was last updated.
    #[cfg_attr(
        feature = "serde",
        serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "opt_timestamp_serde"
        )
    )]
    pub updated_at: Option<Timestamp>,
}

/// Per-Space compute configuration mapping chat defaults and stateless worker profiles to policies.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct SpaceComputeConfig {
    /// Space identifier owning this compute configuration.
    #[cfg_attr(feature = "serde", serde(with = "space_id_serde"))]
    pub space_id: SpaceId,
    /// Default fallback policy id used by Team Leads in this Space when their Brain omits one.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub default_chat_policy_id: Option<String>,
    /// Mapping from stateless [`WorkerProfile`] to [`ComputePolicy`] id.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "BTreeMap::is_empty")
    )]
    pub worker_policies: BTreeMap<WorkerProfile, String>,
    /// Whether this Space's compute grants are explicitly managed (no implicit unbound fallback).
    #[cfg_attr(feature = "serde", serde(default))]
    pub explicit_grants: bool,
    /// Last update timestamp in epoch milliseconds, if persisted.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub updated_at: Option<i64>,
}

#[cfg(feature = "serde")]
mod space_id_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::SpaceId;

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde serialize_with passes fields by reference"
    )]
    pub(super) fn serialize<S: Serializer>(id: &SpaceId, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i64(id.get())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<SpaceId, D::Error> {
        i64::deserialize(deserializer).map(SpaceId::new)
    }
}

#[cfg(feature = "serde")]
mod room_id_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::RoomId;

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde serialize_with passes fields by reference"
    )]
    pub(super) fn serialize<S: Serializer>(id: &RoomId, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i64(id.get())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<RoomId, D::Error> {
        i64::deserialize(deserializer).map(RoomId::new)
    }
}

#[cfg(feature = "serde")]
mod opt_timestamp_serde {
    use jiff::Timestamp;
    use serde::{Deserialize, Deserializer, Serializer};

    #[expect(
        clippy::ref_option,
        reason = "serde serialize_with passes Option fields by reference"
    )]
    pub(super) fn serialize<S: Serializer>(
        value: &Option<Timestamp>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(ts) => serializer.serialize_some(&ts.as_millisecond()),
            None => serializer.serialize_none(),
        }
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Timestamp>, D::Error> {
        let raw = Option::<i64>::deserialize(deserializer)?;
        raw.map(|ms| Timestamp::from_millisecond(ms).map_err(serde::de::Error::custom))
            .transpose()
    }
}

/// Maps a provider registry [`ProviderDriverKind`] onto a compute [`DriverKind`].
#[must_use]
pub const fn driver_to_compute(driver: &ProviderDriverKind) -> DriverKind {
    match driver {
        ProviderDriverKind::Claude => DriverKind::Claude,
        ProviderDriverKind::Acp => DriverKind::Acp,
        ProviderDriverKind::Codex => DriverKind::Codex,
        ProviderDriverKind::OpenCode => DriverKind::OpenCode,
        ProviderDriverKind::Http | ProviderDriverKind::Other(_) => DriverKind::Http,
    }
}

/// Maps a compute [`DriverKind`] back into a [`ProviderDriverKind`].
#[must_use]
pub const fn compute_to_driver(driver: DriverKind) -> ProviderDriverKind {
    match driver {
        DriverKind::Claude => ProviderDriverKind::Claude,
        DriverKind::Acp => ProviderDriverKind::Acp,
        DriverKind::Codex => ProviderDriverKind::Codex,
        DriverKind::OpenCode => ProviderDriverKind::OpenCode,
        DriverKind::Http => ProviderDriverKind::Http,
    }
}

fn is_local_endpoint(raw_url: Option<&str>) -> bool {
    let Some(raw) = raw_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    matches!(
        parsed.host_str(),
        Some("localhost" | "127.0.0.1" | "::1" | "[::1]" | "0.0.0.0")
    )
}

/// Builds a routable [`ComputeTarget`] from a [`ProviderRecord`] and concrete `model`.
#[must_use]
pub fn compute_target_from_record(
    device: &str,
    record: &ProviderRecord,
    model: &str,
    options: BTreeMap<String, String>,
) -> ComputeTarget {
    let cost_class = match record.driver {
        ProviderDriverKind::OpenCode => {
            if record.server_url.is_none() || is_local_endpoint(record.server_url.as_deref()) {
                CostClass::LocalFree
            } else {
                CostClass::MeteredApi
            }
        }
        ProviderDriverKind::Http => {
            if is_local_endpoint(record.base_url.as_deref()) {
                CostClass::LocalFree
            } else {
                CostClass::MeteredApi
            }
        }
        ProviderDriverKind::Claude
        | ProviderDriverKind::Acp
        | ProviderDriverKind::Codex
        | ProviderDriverKind::Other(_) => CostClass::IncludedQuota,
    };

    ComputeTarget {
        device: device.to_owned(),
        instance_id: record.id.as_str().to_owned(),
        driver: driver_to_compute(&record.driver),
        continuation_family: continuation_family(record),
        model: model.to_owned(),
        options,
        cost_class,
        supports_native_swarm: matches!(record.driver, ProviderDriverKind::Claude),
        supports_guarded_gate: true,
    }
}

/// Infers a stateless [`WorkerProfile`] from a task's title, optional brief body, and `ultra` hint.
#[must_use]
pub fn infer_worker_profile(title: &str, body: Option<&str>, ultra: bool) -> WorkerProfile {
    let combined = match body {
        Some(b) if !b.trim().is_empty() => format!("{title} {b}").to_ascii_lowercase(),
        _ => title.to_ascii_lowercase(),
    };
    let has_any = |needles: &[&str]| needles.iter().any(|needle| combined.contains(needle));

    // Strong coding indicators stay on Coding even if a title mentions "review" or "migration".
    if has_any(&[
        "implement",
        "refactor",
        "bug",
        "fix ",
        "fix:",
        "wire ",
        "cutover",
        "endpoint",
        "compile",
        "cargo ",
        "typescript",
        "pull request",
        "unit test",
        "integration test",
    ]) {
        return WorkerProfile::Coding;
    }
    if has_any(&[
        "deploy",
        "provision",
        "release",
        "rollback",
        "restart",
        "systemd",
        "docker",
        "ops ",
        "incident",
        "uptime",
        "maintenance",
    ]) {
        return WorkerProfile::Ops;
    }
    if has_any(&[
        "research",
        "explore",
        "literature",
        "competitive",
        "survey",
        "investigate",
        "benchmark",
        "discover",
    ]) {
        return WorkerProfile::Research;
    }
    if has_any(&[
        "analyze",
        "analyse",
        "analysis",
        "log inspection",
        "inspect logs",
        "metrics",
        "synthesize",
        "synthesis",
        "critique",
        "audit",
    ]) {
        return WorkerProfile::Analysis;
    }
    let _ = ultra;
    WorkerProfile::Coding
}

const fn downgrade_reason_word(reason: DowngradeReason) -> &'static str {
    match reason {
        DowngradeReason::NotDecomposable => "not_decomposable",
        DowngradeReason::LowQuotaHeadroom => "low_quota_headroom",
        DowngradeReason::ConcurrencySaturated => "concurrency_saturated",
        DowngradeReason::NativeSwarmUnsupported => "native_swarm_unsupported",
    }
}

/// Renders the deterministic `[Swarm Budget]` section injected into task worker briefs.
#[must_use]
pub fn render_swarm_budget_block(decision: &SwarmDecision, budget: &SwarmBudget) -> String {
    let mut out = String::from("[Swarm Budget]\n");
    match &decision.mode {
        SwarmMode::Single { downgrade_reason } => {
            let Ok(()) = writeln!(out, "topology: single") else {
                return out;
            };
            let Ok(()) = writeln!(out, "max_parallel: {}", budget.max_parallel) else {
                return out;
            };
            let Ok(()) = writeln!(out, "token_budget: {}", budget.token_budget) else {
                return out;
            };
            if let Some(reason) = downgrade_reason {
                let Ok(()) = writeln!(out, "downgrade_reason: {}", downgrade_reason_word(*reason))
                else {
                    return out;
                };
            }
        }
        SwarmMode::NativeSwarm {
            max_parallel,
            token_budget,
            allow_subagent_model_downgrade,
        } => {
            let Ok(()) = writeln!(out, "topology: native_swarm") else {
                return out;
            };
            let Ok(()) = writeln!(out, "max_parallel: {max_parallel}") else {
                return out;
            };
            let Ok(()) = writeln!(out, "token_budget: {token_budget}") else {
                return out;
            };
            let Ok(()) = writeln!(
                out,
                "allow_subagent_model_downgrade: {allow_subagent_model_downgrade}"
            ) else {
                return out;
            };
        }
        SwarmMode::MacroDag {
            max_parallel_lanes,
            per_lane_token_budget,
            allow_cross_provider_lanes,
        } => {
            let Ok(()) = writeln!(out, "topology: macro_dag") else {
                return out;
            };
            let Ok(()) = writeln!(out, "max_parallel_lanes: {max_parallel_lanes}") else {
                return out;
            };
            let Ok(()) = writeln!(out, "per_lane_token_budget: {per_lane_token_budget}") else {
                return out;
            };
            let Ok(()) = writeln!(out, "total_token_budget: {}", budget.token_budget) else {
                return out;
            };
            let Ok(()) = writeln!(
                out,
                "allow_cross_provider_lanes: {allow_cross_provider_lanes}"
            ) else {
                return out;
            };
        }
    }
    let Ok(()) = writeln!(
        out,
        "requires_owner_approval: {}",
        budget.requires_owner_approval
    ) else {
        return out;
    };
    let Ok(()) = writeln!(out, "rationale: {}", decision.reason) else {
        return out;
    };
    out
}

/// Scrubs all text fields of `ctx` through [`key_mask::mask`] (with `extra_secrets`) and builds
/// a bounded [`HandoffDirective`] via [`opensecond_compute::build_handoff_directive`].
#[must_use]
pub fn build_scrubbed_handoff(
    mut ctx: HandoffContext,
    extra_secrets: &[String],
) -> HandoffDirective {
    let scrub = |text: &str| key_mask::mask(text, extra_secrets, None);
    ctx.task_title = scrub(&ctx.task_title);
    ctx.quota_hit.message = scrub(&ctx.quota_hit.message);
    if let Some(worktree) = ctx.worktree.as_mut() {
        worktree.unstaged_diff_stat = scrub(&worktree.unstaged_diff_stat);
        worktree.staged_files = worktree.staged_files.iter().map(|s| scrub(s)).collect();
        worktree.untracked_files = worktree.untracked_files.iter().map(|s| scrub(s)).collect();
    }
    for step in &mut ctx.plan_steps {
        step.title = scrub(&step.title);
    }
    ctx.recent_notes = ctx.recent_notes.iter().map(|n| scrub(n)).collect();
    build_handoff_directive(&ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::InstanceId;

    #[test]
    fn build_scrubbed_handoff_masks_secrets_and_caps_chars() {
        let from_target = ComputeTarget {
            device: "server".to_owned(),
            instance_id: "claude-a".to_owned(),
            driver: DriverKind::Claude,
            continuation_family: "claude".to_owned(),
            model: "claude-opus-4-6".to_owned(),
            options: BTreeMap::new(),
            cost_class: CostClass::IncludedQuota,
            supports_native_swarm: true,
            supports_guarded_gate: true,
        };
        let to_target = ComputeTarget {
            device: "workstation".to_owned(),
            instance_id: "acp".to_owned(),
            driver: DriverKind::Acp,
            continuation_family: "acp:acp".to_owned(),
            model: "gemini-2.5-pro".to_owned(),
            options: BTreeMap::new(),
            cost_class: CostClass::IncludedQuota,
            supports_native_swarm: false,
            supports_guarded_gate: true,
        };
        let big_note = format!(
            "Found secret sk-ant-api03-1234567890abcdef1234567890abcdef and custom_super_secret_token {}",
            "x".repeat(15_000)
        );
        let ctx = HandoffContext {
            task_id: 42,
            task_title: "Migrate token xoxb-1234567890-abcdef".to_owned(),
            from_target,
            to_target,
            fence_token: 9,
            quota_hit: QuotaHit {
                kind: "five_hour".to_owned(),
                retry_after_ms: None,
                reset_at_ms: Some(2_000_000),
                message: "hit sk-proj-9876543210abcdef1234567890".to_owned(),
            },
            worktree: Some(GitWorktreeSnapshot {
                worktree_path: "/tmp/wt-42".to_owned(),
                branch: "feat/42".to_owned(),
                base_sha: "abc123".to_owned(),
                head_sha: "def456".to_owned(),
                staged_files: vec!["src/lib.rs".to_owned()],
                unstaged_diff_stat: "src/lib.rs | 4 ++--".to_owned(),
                untracked_files: vec!["notes.txt".to_owned()],
            }),
            plan_steps: vec![
                PlanStepSnapshot {
                    step_id: 1,
                    title: "Read schema".to_owned(),
                    status: "done".to_owned(),
                },
                PlanStepSnapshot {
                    step_id: 2,
                    title: "Implement cutover".to_owned(),
                    status: "doing".to_owned(),
                },
            ],
            recent_notes: vec![big_note],
            max_chars: MAX_HANDOFF_CHARS,
        };

        let directive = build_scrubbed_handoff(ctx, &["custom_super_secret_token".to_owned()]);
        assert_eq!(directive.worktree_path.as_deref(), Some("/tmp/wt-42"));
        assert_eq!(directive.branch.as_deref(), Some("feat/42"));
        assert!(directive.user_turn_envelope.chars().count() <= MAX_HANDOFF_CHARS);
        assert!(
            !directive
                .user_turn_envelope
                .contains("1234567890abcdef1234567890abcdef"),
            "{}",
            directive.user_turn_envelope
        );
        assert!(
            !directive
                .user_turn_envelope
                .contains("custom_super_secret_token"),
            "{}",
            directive.user_turn_envelope
        );
        assert!(
            !directive.user_turn_envelope.contains("xoxb-1234567890"),
            "{}",
            directive.user_turn_envelope
        );
        assert!(directive.user_turn_envelope.contains("[x] #1: Read schema"));
        assert!(
            directive
                .user_turn_envelope
                .contains("[>] #2: Implement cutover")
        );
    }

    #[test]
    fn render_swarm_budget_block_formats_all_topologies() {
        for (decision, expected) in [
            (
                SwarmDecision {
                    mode: SwarmMode::Single {
                        downgrade_reason: Some(DowngradeReason::LowQuotaHeadroom),
                    },
                    requires_owner_approval: false,
                    reason: "Headroom low".to_owned(),
                },
                ["topology: single", "downgrade_reason: low_quota_headroom"],
            ),
            (
                SwarmDecision {
                    mode: SwarmMode::NativeSwarm {
                        max_parallel: 3,
                        token_budget: 900_000,
                        allow_subagent_model_downgrade: true,
                    },
                    requires_owner_approval: false,
                    reason: "Native swarm ready".to_owned(),
                },
                [
                    "topology: native_swarm",
                    "allow_subagent_model_downgrade: true",
                ],
            ),
            (
                SwarmDecision {
                    mode: SwarmMode::MacroDag {
                        max_parallel_lanes: 2,
                        per_lane_token_budget: 500_000,
                        allow_cross_provider_lanes: true,
                    },
                    requires_owner_approval: true,
                    reason: "Macro DAG across providers".to_owned(),
                },
                ["topology: macro_dag", "allow_cross_provider_lanes: true"],
            ),
        ] {
            let budget = SwarmBudget::from_decision(&decision, 250_000);
            let rendered = render_swarm_budget_block(&decision, &budget);
            assert!(rendered.starts_with("[Swarm Budget]\n"), "{rendered}");
            for needle in expected {
                assert!(rendered.contains(needle), "{rendered}");
            }
        }
    }

    #[test]
    fn compute_target_from_record_derives_capabilities_and_cost_class() {
        let claude = ProviderRecord::new(
            InstanceId::new("claude-main").unwrap(),
            ProviderDriverKind::Claude,
            "Claude",
        );
        let c_target =
            compute_target_from_record("server", &claude, "claude-opus-4-6", BTreeMap::new());
        assert!(c_target.supports_native_swarm);
        assert_eq!(c_target.cost_class, CostClass::IncludedQuota);
        assert_eq!(c_target.continuation_family, "claude");

        let mut http_remote = ProviderRecord::new(
            InstanceId::new("anthropic-api").unwrap(),
            ProviderDriverKind::Http,
            "API",
        );
        http_remote.base_url = Some("https://api.anthropic.com".to_owned());
        let h_target =
            compute_target_from_record("runner-1", &http_remote, "claude-sonnet", BTreeMap::new());
        assert_eq!(h_target.cost_class, CostClass::MeteredApi);

        let oc_local = ProviderRecord::new(
            InstanceId::new("opencode-local").unwrap(),
            ProviderDriverKind::OpenCode,
            "Local",
        );
        let o_target =
            compute_target_from_record("runner-1", &oc_local, "qwen3-coder", BTreeMap::new());
        assert!(!o_target.supports_native_swarm);
        assert_eq!(o_target.cost_class, CostClass::LocalFree);
    }

    #[test]
    fn infer_worker_profile_classifies_workloads() {
        assert_eq!(
            infer_worker_profile("Implement compute policy router", None, false),
            WorkerProfile::Coding
        );
        assert_eq!(
            infer_worker_profile("Deploy release bundle and verify systemd", None, false),
            WorkerProfile::Ops
        );
        assert_eq!(
            infer_worker_profile("Research benchmark numbers across models", None, true),
            WorkerProfile::Research
        );
        assert_eq!(
            infer_worker_profile("Audit server error logs and metrics", None, false),
            WorkerProfile::Analysis
        );
    }
}
