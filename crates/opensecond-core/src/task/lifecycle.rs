//! Pure zero-I/O 4-state lifecycle for unfinished tasks, host placement validation,
//! start-deadline escalation rules, and server-computed Needs You derivation.

use jiff::{SignedDuration, Timestamp};

use crate::agents::AgentId;
use crate::compute::DriverKind;

fn driver_label(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::Claude => "claude",
        DriverKind::Acp => "acp",
        DriverKind::Codex => "codex",
        DriverKind::OpenCode => "opencode",
        DriverKind::Http => "http",
    }
}

/// Default deadline for a `Scheduled` task to acquire a live runner (2 minutes).
pub const START_DEADLINE_SECS: i64 = 120;

/// Party a [`UnfinishedTaskState::Waiting`] task is blocked on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaitingParty {
    /// Waiting on the human owner (surfaces directly in Needs You).
    Owner,
    /// Waiting on a configured agent.
    Agent(AgentId),
    /// Waiting on another external party or system.
    External(String),
}

/// Actionable hard failure cause preventing a task from running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskFailureCause {
    /// Required or pinned runner host is offline or missing.
    HostOffline {
        /// Target machine identifier.
        machine: String,
    },
    /// Target host cannot run the agent's required provider/driver.
    ProviderIncompatible {
        /// Agent owning the task.
        agent: AgentId,
        /// Required driver name.
        driver: String,
        /// Host checked (or `"any"` when fleet-wide).
        machine: String,
        /// Actionable explanation.
        detail: String,
    },
    /// No online compatible runner exists.
    NoCompatibleRunner {
        /// Actionable explanation.
        detail: String,
    },
    /// Owning agent is disabled or missing.
    AgentDisabled {
        /// Disabled agent id.
        agent: AgentId,
    },
    /// Task failed to acquire a live runner before its start deadline.
    StartDeadlineExceeded {
        /// Deadline that elapsed.
        deadline: Timestamp,
        /// Actionable explanation.
        detail: String,
    },
    /// Runner dispatch failed with an explicit error.
    DispatchError {
        /// Error detail.
        detail: String,
    },
}

impl TaskFailureCause {
    /// Whether this failure requires owner action (and should surface in Needs You).
    #[must_use]
    pub const fn is_owner_actionable(&self) -> bool {
        matches!(
            self,
            Self::HostOffline { .. }
                | Self::ProviderIncompatible { .. }
                | Self::NoCompatibleRunner { .. }
                | Self::AgentDisabled { .. }
        )
    }

    /// Plain-English actionable description for UI and escalation lines.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::HostOffline { machine } => {
                format!("Runner '{machine}' is offline. Bring it online or retarget this task.")
            }
            Self::ProviderIncompatible { detail, .. }
            | Self::NoCompatibleRunner { detail }
            | Self::StartDeadlineExceeded { detail, .. }
            | Self::DispatchError { detail } => detail.clone(),
            Self::AgentDisabled { agent } => {
                format!("Agent '{agent}' is disabled. Re-enable or reassign this task.")
            }
        }
    }
}

/// Strict 4-state partition for every unfinished task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnfinishedTaskState {
    /// Attached to a live runner session or active detached unit.
    Running {
        /// Live session or unit identifier.
        session_or_unit: String,
    },
    /// Queued or watch/schedule-backed with an explicit deadline to start.
    Scheduled {
        /// Deadline by which the task should start running.
        start_by: Timestamp,
    },
    /// Explicitly waiting on the owner, another agent, or an external party.
    Waiting {
        /// Party the task waits on.
        party: WaitingParty,
        /// Plain reason or action text.
        reason: String,
        /// When waiting began.
        since: Timestamp,
    },
    /// Hard failure with an actionable cause. Never displayed as "Ready to start".
    Failed {
        /// Actionable failure cause.
        cause: TaskFailureCause,
    },
}

/// Inputs required to derive a task's [`UnfinishedTaskState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskLifecycleInput {
    /// Active live session or detached unit identifier, if running now.
    pub live_session_or_unit: Option<String>,
    /// Waiting party when the task explicitly waits on someone.
    pub waiting_party: Option<WaitingParty>,
    /// Reason/action associated with `waiting_party`.
    pub waiting_reason: Option<String>,
    /// Timestamp when waiting began.
    pub waiting_since: Option<Timestamp>,
    /// Hard placement, provider, host, or dispatch failure cause, if any.
    pub failure: Option<TaskFailureCause>,
    /// Explicit scheduled/watch/parked start deadline, if known.
    pub scheduled_start_by: Option<Timestamp>,
    /// Timestamp when the task entered the queued/todo state.
    pub queued_since: Timestamp,
}

/// Derives the strict 4-state [`UnfinishedTaskState`] for an unfinished task at `now`.
#[must_use]
pub fn derive_unfinished_state(input: &TaskLifecycleInput, now: Timestamp) -> UnfinishedTaskState {
    if let Some(unit) = input
        .live_session_or_unit
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return UnfinishedTaskState::Running {
            session_or_unit: unit.to_owned(),
        };
    }
    if let Some(party) = input.waiting_party.clone() {
        let reason = input
            .waiting_reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Waiting for response")
            .to_owned();
        let since = input.waiting_since.unwrap_or(now);
        return UnfinishedTaskState::Waiting {
            party,
            reason,
            since,
        };
    }
    if let Some(cause) = input.failure.clone() {
        return UnfinishedTaskState::Failed { cause };
    }
    let start_by = input.scheduled_start_by.unwrap_or_else(|| {
        input
            .queued_since
            .checked_add(SignedDuration::from_secs(START_DEADLINE_SECS))
            .unwrap_or(input.queued_since)
    });
    UnfinishedTaskState::Scheduled { start_by }
}

/// Why a task belongs in the server-computed Needs You queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NeedsYouReason {
    /// Explicit owner decision or approval.
    DecisionOrApproval {
        /// Plain action or question text.
        reason: String,
        /// When waiting began.
        since: Timestamp,
    },
    /// Owner-actionable hard failure (offline host, incompatible provider, missed deadline, etc.).
    OwnerActionableFailure {
        /// Actionable failure cause.
        cause: TaskFailureCause,
    },
}

/// Derives whether an [`UnfinishedTaskState`] belongs in the server-computed Needs You queue.
#[must_use]
pub fn derive_needs_you(state: &UnfinishedTaskState) -> Option<NeedsYouReason> {
    match state {
        UnfinishedTaskState::Waiting {
            party: WaitingParty::Owner,
            reason,
            since,
        } => Some(NeedsYouReason::DecisionOrApproval {
            reason: reason.clone(),
            since: *since,
        }),
        UnfinishedTaskState::Failed { cause } if cause.is_owner_actionable() => {
            Some(NeedsYouReason::OwnerActionableFailure {
                cause: cause.clone(),
            })
        }
        UnfinishedTaskState::Running { .. }
        | UnfinishedTaskState::Scheduled { .. }
        | UnfinishedTaskState::Waiting { .. }
        | UnfinishedTaskState::Failed { .. } => None,
    }
}

/// Engine capability snapshot for one runner host.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each boolean tracks an independent host engine capability"
)]
pub struct HostCapabilities {
    /// Runner machine identifier.
    pub machine: String,
    /// Whether the runner is currently online.
    pub online: bool,
    /// Whether the runner can execute Claude Code sessions.
    pub supports_claude: bool,
    /// Whether the runner has an ACP engine.
    pub supports_acp: bool,
    /// Advertised ACP model identifiers (empty means any when `supports_acp` is true).
    pub acp_models: Vec<String>,
    /// Whether the runner has a Codex engine.
    pub supports_codex: bool,
}

impl HostCapabilities {
    fn supports_driver(&self, driver: DriverKind, requested_model: Option<&str>) -> bool {
        match driver {
            DriverKind::Acp => {
                if !self.supports_acp {
                    return false;
                }
                match requested_model.map(str::trim).filter(|m| !m.is_empty()) {
                    Some(model) if !self.acp_models.is_empty() => {
                        self.acp_models.iter().any(|m| m == model)
                    }
                    _ => true,
                }
            }
            DriverKind::Claude | DriverKind::Http => self.supports_claude,
            DriverKind::Codex => self.supports_codex,
            DriverKind::OpenCode => {
                self.supports_claude || self.supports_acp || self.supports_codex
            }
        }
    }

    const fn has_any_engine(&self) -> bool {
        self.supports_claude || self.supports_acp || self.supports_codex
    }
}

/// Placement request evaluated when creating or dispatching a task onto a runner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacementRequest {
    /// Agent owning the task.
    pub agent_id: AgentId,
    /// Required driver from agent brain / policy, if any.
    pub required_driver: Option<DriverKind>,
    /// When `true`, forbids falling back to another driver on mismatch.
    pub strict_provider: bool,
    /// Specific requested model id, if any.
    pub requested_model: Option<String>,
    /// Pinned machine required by room/parent/Space target, if any.
    pub pinned_machine: Option<String>,
}

/// Outcome of [`validate_host_placement`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlacementDecision {
    /// Dispatch to `machine` (`fallback_used` is true when a non-preferred driver was allowed).
    Assign {
        /// Selected runner machine.
        machine: String,
        /// Whether a non-strict driver fallback was used.
        fallback_used: bool,
    },
    /// Cannot place cleanly; fail fast with an actionable cause.
    Fail(TaskFailureCause),
}

/// Validates provider/host compatibility at creation or dispatch time so incompatible tasks fail
/// fast or route to a compatible online runner instead of looping silently.
#[must_use]
pub fn validate_host_placement(
    req: &PlacementRequest,
    hosts: &[HostCapabilities],
) -> PlacementDecision {
    let model = req.requested_model.as_deref();
    if let Some(pinned) = req
        .pinned_machine
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let Some(host) = hosts.iter().find(|h| h.machine == pinned && h.online) else {
            return PlacementDecision::Fail(TaskFailureCause::HostOffline {
                machine: pinned.to_owned(),
            });
        };
        if let Some(driver) = req.required_driver {
            if host.supports_driver(driver, model) {
                return PlacementDecision::Assign {
                    machine: host.machine.clone(),
                    fallback_used: false,
                };
            }
            if req.strict_provider {
                return PlacementDecision::Fail(TaskFailureCause::ProviderIncompatible {
                    agent: req.agent_id.clone(),
                    driver: driver_label(driver).to_owned(),
                    machine: host.machine.clone(),
                    detail: format!(
                        "Agent '{}' is locked to provider '{}' which is unavailable on runner '{}'.",
                        req.agent_id,
                        driver_label(driver),
                        host.machine
                    ),
                });
            }
            if host.has_any_engine() {
                return PlacementDecision::Assign {
                    machine: host.machine.clone(),
                    fallback_used: true,
                };
            }
            return PlacementDecision::Fail(TaskFailureCause::ProviderIncompatible {
                agent: req.agent_id.clone(),
                driver: driver_label(driver).to_owned(),
                machine: host.machine.clone(),
                detail: format!(
                    "Runner '{}' has no compatible engine for agent '{}'.",
                    host.machine, req.agent_id
                ),
            });
        }
        return if host.has_any_engine() {
            PlacementDecision::Assign {
                machine: host.machine.clone(),
                fallback_used: false,
            }
        } else {
            PlacementDecision::Fail(TaskFailureCause::NoCompatibleRunner {
                detail: format!("Runner '{pinned}' has no available execution engine."),
            })
        };
    }

    let online: Vec<&HostCapabilities> = hosts.iter().filter(|h| h.online).collect();
    if online.is_empty() {
        return PlacementDecision::Fail(TaskFailureCause::NoCompatibleRunner {
            detail: "No online runner is available to start this task.".to_owned(),
        });
    }
    if let Some(driver) = req.required_driver {
        if let Some(matched) = online.iter().find(|h| h.supports_driver(driver, model)) {
            return PlacementDecision::Assign {
                machine: matched.machine.clone(),
                fallback_used: false,
            };
        }
        if req.strict_provider {
            return PlacementDecision::Fail(TaskFailureCause::ProviderIncompatible {
                agent: req.agent_id.clone(),
                driver: driver_label(driver).to_owned(),
                machine: "any".to_owned(),
                detail: format!(
                    "Agent '{}' is locked to provider '{}' and no online runner supports it.",
                    req.agent_id,
                    driver_label(driver)
                ),
            });
        }
    }
    if let Some(any) = online.iter().find(|h| h.has_any_engine()) {
        return PlacementDecision::Assign {
            machine: any.machine.clone(),
            fallback_used: req.required_driver.is_some(),
        };
    }
    PlacementDecision::Fail(TaskFailureCause::NoCompatibleRunner {
        detail: "No online runner has a compatible execution engine.".to_owned(),
    })
}

/// Inputs for [`is_start_deadline_eligible`]: checks whether a task may be evaluated by the
/// 2-minute start-deadline sweeper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartDeadlineEligibility {
    /// Whether the task is already closed (`done` or `canceled`).
    pub is_closed: bool,
    /// Timestamp when the task was created.
    pub created_at: Timestamp,
    /// Most recent explicit active dispatch/kickoff timestamp recorded for the task, if any.
    pub dispatched_at: Option<Timestamp>,
    /// Persistent sweeper baseline/cutoff timestamp, if initialized.
    pub sweeper_baseline: Option<Timestamp>,
    /// Timestamp of the task's most recent run (`started`, falling back to `requested` or
    /// `ended`), if it has already executed on a runner.
    pub last_run_at: Option<Timestamp>,
    /// Whether all configured runner concurrency slots are currently occupied.
    pub slots_busy: bool,
    /// Whether the task has an explicit recorded placement or dispatch failure.
    pub has_hard_failure: bool,
}

/// Returns `true` when a task is eligible for the 2-minute start-deadline check:
/// - Closed (`done`/`canceled`) tasks are never eligible.
/// - Tasks that already ran for the current dispatch attempt are never eligible.
/// - Tasks legitimately queued behind full runner slots without a hard failure are not eligible.
/// - With a sweeper baseline, only tasks created at/after the baseline or explicitly
///   dispatched at/after the baseline qualify (no retroactive triggers for pre-existing tasks).
/// - Without a baseline, only tasks with an explicit active dispatch timestamp qualify.
#[must_use]
pub fn is_start_deadline_eligible(input: StartDeadlineEligibility) -> bool {
    if input.is_closed {
        return false;
    }
    if let Some(run_at) = input.last_run_at {
        let covered = match input.dispatched_at {
            None => true,
            Some(dispatched) => run_at.as_millisecond() >= dispatched.as_millisecond(),
        };
        if covered {
            return false;
        }
    }
    if input.slots_busy && !input.has_hard_failure {
        return false;
    }
    match (input.sweeper_baseline, input.dispatched_at) {
        (Some(baseline), Some(dispatched)) => dispatched >= baseline,
        (Some(baseline), None) => input.created_at >= baseline,
        (None, Some(_)) => true,
        (None, None) => false,
    }
}

/// Action emitted by [`evaluate_start_deadline`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartDeadlineAction {
    /// Leave the task untouched.
    NoAction,
    /// Escalate the operational start failure to Main and record the failure cause.
    EscalateToMainAndFail {
        /// Operational failure cause.
        cause: TaskFailureCause,
    },
}

/// Evaluates whether a `Scheduled` or `Failed` task should escalate an operational start failure
/// to Main at `now`. Start-deadline failures never escalate into the owner's Needs You queue.
#[must_use]
pub fn evaluate_start_deadline(
    state: &UnfinishedTaskState,
    placement: Option<&PlacementDecision>,
    escalated_to_main: bool,
    now: Timestamp,
) -> StartDeadlineAction {
    if escalated_to_main {
        return StartDeadlineAction::NoAction;
    }
    match state {
        UnfinishedTaskState::Scheduled { start_by } if now >= *start_by => {
            let cause = match placement {
                Some(PlacementDecision::Fail(fail)) => fail.clone(),
                _ => TaskFailureCause::StartDeadlineExceeded {
                    deadline: *start_by,
                    detail: "Task failed to start on any runner within 2 minutes.".to_owned(),
                },
            };
            StartDeadlineAction::EscalateToMainAndFail { cause }
        }
        UnfinishedTaskState::Failed { cause } => StartDeadlineAction::EscalateToMainAndFail {
            cause: cause.clone(),
        },
        UnfinishedTaskState::Running { .. }
        | UnfinishedTaskState::Scheduled { .. }
        | UnfinishedTaskState::Waiting { .. } => StartDeadlineAction::NoAction,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(secs: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + secs).expect("valid timestamp")
    }

    fn agent(id: &str) -> AgentId {
        AgentId::parse(id).expect("valid agent id")
    }

    #[test]
    fn unfinished_state_strictly_partitions_four_states() {
        let now = ts(300);
        let running = derive_unfinished_state(
            &TaskLifecycleInput {
                live_session_or_unit: Some("r-123".to_owned()),
                waiting_party: Some(WaitingParty::Owner),
                waiting_reason: Some("ignored while running".to_owned()),
                waiting_since: Some(ts(100)),
                failure: None,
                scheduled_start_by: None,
                queued_since: ts(0),
            },
            now,
        );
        assert_eq!(
            running,
            UnfinishedTaskState::Running {
                session_or_unit: "r-123".to_owned()
            }
        );
        assert_eq!(derive_needs_you(&running), None);

        let waiting = derive_unfinished_state(
            &TaskLifecycleInput {
                live_session_or_unit: None,
                waiting_party: Some(WaitingParty::Owner),
                waiting_reason: Some("Approve deploy".to_owned()),
                waiting_since: Some(ts(150)),
                failure: None,
                scheduled_start_by: None,
                queued_since: ts(0),
            },
            now,
        );
        assert!(matches!(
            derive_needs_you(&waiting),
            Some(NeedsYouReason::DecisionOrApproval { .. })
        ));

        let failed = derive_unfinished_state(
            &TaskLifecycleInput {
                live_session_or_unit: None,
                waiting_party: None,
                waiting_reason: None,
                waiting_since: None,
                failure: Some(TaskFailureCause::HostOffline {
                    machine: "pc".to_owned(),
                }),
                scheduled_start_by: None,
                queued_since: ts(0),
            },
            now,
        );
        assert!(matches!(
            derive_needs_you(&failed),
            Some(NeedsYouReason::OwnerActionableFailure { .. })
        ));

        let scheduled = derive_unfinished_state(
            &TaskLifecycleInput {
                live_session_or_unit: None,
                waiting_party: None,
                waiting_reason: None,
                waiting_since: None,
                failure: None,
                scheduled_start_by: None,
                queued_since: ts(200),
            },
            now,
        );
        assert_eq!(
            scheduled,
            UnfinishedTaskState::Scheduled { start_by: ts(320) }
        );
        assert_eq!(derive_needs_you(&scheduled), None);
    }

    #[test]
    fn host_placement_checks_acp_strict_provider_and_fallback() {
        let hosts = vec![
            HostCapabilities {
                machine: "claude-box".to_owned(),
                online: true,
                supports_claude: true,
                supports_acp: false,
                acp_models: Vec::new(),
                supports_codex: false,
            },
            HostCapabilities {
                machine: "acp-box".to_owned(),
                online: true,
                supports_claude: true,
                supports_acp: true,
                acp_models: vec!["gemini-pro".to_owned()],
                supports_codex: false,
            },
            HostCapabilities {
                machine: "offline-box".to_owned(),
                online: false,
                supports_claude: true,
                supports_acp: true,
                acp_models: Vec::new(),
                supports_codex: false,
            },
        ];

        // Unpinned strict ACP routes to compatible runner.
        let strict_acp = PlacementRequest {
            agent_id: agent("specialist"),
            required_driver: Some(DriverKind::Acp),
            strict_provider: true,
            requested_model: Some("gemini-pro".to_owned()),
            pinned_machine: None,
        };
        assert_eq!(
            validate_host_placement(&strict_acp, &hosts),
            PlacementDecision::Assign {
                machine: "acp-box".to_owned(),
                fallback_used: false,
            }
        );

        // Pinned to non-ACP host with strict_provider fails fast.
        let strict_mismatch = PlacementRequest {
            pinned_machine: Some("claude-box".to_owned()),
            ..strict_acp.clone()
        };
        assert!(matches!(
            validate_host_placement(&strict_mismatch, &hosts),
            PlacementDecision::Fail(TaskFailureCause::ProviderIncompatible { .. })
        ));

        // Non-strict mismatch falls back cleanly on pinned host.
        let soft_mismatch = PlacementRequest {
            strict_provider: false,
            ..strict_mismatch
        };
        assert_eq!(
            validate_host_placement(&soft_mismatch, &hosts),
            PlacementDecision::Assign {
                machine: "claude-box".to_owned(),
                fallback_used: true,
            }
        );

        // Offline pinned host fails fast with HostOffline.
        let offline = PlacementRequest {
            pinned_machine: Some("offline-box".to_owned()),
            ..strict_acp
        };
        assert_eq!(
            validate_host_placement(&offline, &hosts),
            PlacementDecision::Fail(TaskFailureCause::HostOffline {
                machine: "offline-box".to_owned(),
            })
        );
    }

    #[test]
    fn start_deadline_escalates_to_main_only_and_never_surfaces_in_needs_you() {
        let scheduled = UnfinishedTaskState::Scheduled { start_by: ts(120) };
        assert_eq!(
            evaluate_start_deadline(&scheduled, None, false, ts(119)),
            StartDeadlineAction::NoAction
        );
        let first = evaluate_start_deadline(&scheduled, None, false, ts(120));
        let cause = match first {
            StartDeadlineAction::EscalateToMainAndFail { cause } => cause,
            StartDeadlineAction::NoAction => {
                panic!("expected EscalateToMainAndFail, got NoAction")
            }
        };
        assert!(matches!(
            cause,
            TaskFailureCause::StartDeadlineExceeded { .. }
        ));
        assert!(!cause.is_owner_actionable());
        assert_eq!(
            derive_needs_you(&UnfinishedTaskState::Failed { cause }),
            None
        );
        assert_eq!(
            evaluate_start_deadline(&scheduled, None, true, ts(240)),
            StartDeadlineAction::NoAction
        );
    }

    #[test]
    fn start_deadline_eligibility_enforces_baseline_cutoff_dispatch_and_closed_guard() {
        let baseline = ts(1_000);
        assert!(!is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(999),
            dispatched_at: None,
            sweeper_baseline: Some(baseline),
            last_run_at: None,
            slots_busy: false,
            has_hard_failure: false,
        }));
        assert!(is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(1_000),
            dispatched_at: None,
            sweeper_baseline: Some(baseline),
            last_run_at: None,
            slots_busy: false,
            has_hard_failure: false,
        }));
        assert!(is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(1_500),
            dispatched_at: None,
            sweeper_baseline: Some(baseline),
            last_run_at: None,
            slots_busy: false,
            has_hard_failure: false,
        }));
        assert!(is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(500),
            dispatched_at: Some(ts(1_000)),
            sweeper_baseline: Some(baseline),
            last_run_at: None,
            slots_busy: false,
            has_hard_failure: false,
        }));
        assert!(!is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(500),
            dispatched_at: Some(ts(999)),
            sweeper_baseline: Some(baseline),
            last_run_at: None,
            slots_busy: false,
            has_hard_failure: false,
        }));
        assert!(!is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(1_500),
            dispatched_at: None,
            sweeper_baseline: None,
            last_run_at: None,
            slots_busy: false,
            has_hard_failure: false,
        }));
        assert!(is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(500),
            dispatched_at: Some(ts(600)),
            sweeper_baseline: None,
            last_run_at: None,
            slots_busy: false,
            has_hard_failure: false,
        }));
        // Closed tasks are never eligible even when created and dispatched after baseline.
        assert!(!is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: true,
            created_at: ts(1_500),
            dispatched_at: Some(ts(1_600)),
            sweeper_baseline: Some(baseline),
            last_run_at: None,
            slots_busy: false,
            has_hard_failure: false,
        }));
        assert!(!is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: true,
            created_at: ts(500),
            dispatched_at: Some(ts(600)),
            sweeper_baseline: None,
            last_run_at: None,
            slots_busy: false,
            has_hard_failure: false,
        }));
    }

    #[test]
    fn start_deadline_eligibility_skips_completed_runs_and_slot_queued_tasks() {
        let baseline = ts(1_000);
        // Task already ran without a newer dispatch timestamp -> never a start failure.
        assert!(!is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(1_200),
            dispatched_at: None,
            sweeper_baseline: Some(baseline),
            last_run_at: Some(ts(1_201)),
            slots_busy: false,
            has_hard_failure: false,
        }));
        // Run started at or after the dispatch timestamp (including same millisecond) -> covered.
        assert!(!is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(1_200),
            dispatched_at: Some(ts(1_300)),
            sweeper_baseline: Some(baseline),
            last_run_at: Some(ts(1_300)),
            slots_busy: false,
            has_hard_failure: false,
        }));
        assert!(!is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(1_200),
            dispatched_at: Some(ts(1_300)),
            sweeper_baseline: Some(baseline),
            last_run_at: Some(ts(1_305)),
            slots_busy: false,
            has_hard_failure: false,
        }));
        // Explicit re-dispatch after an earlier run with slots free -> eligible again.
        assert!(is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(1_200),
            dispatched_at: Some(ts(1_400)),
            sweeper_baseline: Some(baseline),
            last_run_at: Some(ts(1_300)),
            slots_busy: false,
            has_hard_failure: false,
        }));
        // Queued behind full runner slots without a hard failure -> not eligible.
        assert!(!is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(1_200),
            dispatched_at: Some(ts(1_200)),
            sweeper_baseline: Some(baseline),
            last_run_at: None,
            slots_busy: true,
            has_hard_failure: false,
        }));
        // Hard placement/dispatch failure still escalates even when slots are busy.
        assert!(is_start_deadline_eligible(StartDeadlineEligibility {
            is_closed: false,
            created_at: ts(1_200),
            dispatched_at: Some(ts(1_200)),
            sweeper_baseline: Some(baseline),
            last_run_at: None,
            slots_busy: true,
            has_hard_failure: true,
        }));
    }
}
