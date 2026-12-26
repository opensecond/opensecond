// License: PolyForm-Noncommercial-1.0.0

//! Pure 4-layer Definition-of-Done (`DoD`) evaluator, evidence trust guards, canonical transition
//! matrix, `task_done` demotion rules, and assignment validators.

use std::collections::BTreeSet;

use super::types::{
    ActorKind, AssignmentRole, CheckKind, CheckStatus, ChildWorkItem, ClosureKind, DodOutcome,
    EvidenceDetail, EvidenceKind, EvidenceState, EvidenceTrustLevel, PrincipalKind, WorkActor,
    WorkAssignment, WorkCheck, WorkEventKind, WorkEvidence, WorkRefusal, WorkStatus,
};

/// Planned outcome of an authorized stage transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransitionPlan {
    /// Starting lifecycle stage.
    pub from: WorkStatus,
    /// Resulting lifecycle stage.
    pub to: WorkStatus,
    /// Closure classification set when `to == WorkStatus::Done`.
    pub closure_kind: Option<ClosureKind>,
    /// Audit event kind to append for the transition.
    pub event_kind: WorkEventKind,
}

/// Resolution returned for a `task_done` or `status=done` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DoneResolution {
    /// Request satisfied `DoD` (or authorized 0-check manual close) and transitions to `Done`.
    Closed {
        /// Target stage (`WorkStatus::Done`).
        to: WorkStatus,
        /// `Verified` for evidence-backed completion, `Manual` for 0-check manual close.
        closure_kind: ClosureKind,
        /// Event kind to record (`StatusChanged` or `ManualClose`).
        event_kind: WorkEventKind,
    },
    /// Required checks or required children remain unmet; item lands in `InReview`.
    DemotedToInReview {
        /// Target stage (`WorkStatus::InReview`).
        to: WorkStatus,
        /// Whether the item was already in `InReview` before the request.
        already_in_review: bool,
        /// Required checks that are pending or lack valid satisfaction metadata.
        pending_check_ids: Vec<i64>,
        /// Required checks in `Failed` state.
        failed_check_ids: Vec<i64>,
        /// Required children still in an active stage.
        open_child_ids: Vec<i64>,
    },
}

/// Planned outcome of an explicit pre-ship revert (`Done -> InReview`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreShipRevertPlan {
    /// Starting stage (`WorkStatus::Done`).
    pub from: WorkStatus,
    /// Resulting stage (`WorkStatus::InReview`).
    pub to: WorkStatus,
    /// Event kind to record (`WorkEventKind::RevertedBeforeShip`).
    pub event_kind: WorkEventKind,
    /// Optional trimmed revert reason for the audit log.
    pub reason: Option<String>,
}

/// Validates whether an evidence record with `trust` is allowed to satisfy `check_kind`.
///
/// [`EvidenceTrustLevel::UnverifiedClaim`] is unconditionally rejected for every check kind.
///
/// # Errors
///
/// Returns [`WorkRefusal::InsufficientEvidenceTrust`] when `trust` cannot satisfy `check_kind`.
pub const fn validate_evidence_trust_for_check(
    trust: EvidenceTrustLevel,
    check_kind: CheckKind,
) -> Result<(), WorkRefusal> {
    let allowed = match check_kind {
        CheckKind::PrMerged | CheckKind::CiGreen => {
            matches!(trust, EvidenceTrustLevel::VerifiedExternal)
        }
        CheckKind::OwnerAccepted => matches!(trust, EvidenceTrustLevel::VerifiedHuman),
        CheckKind::ArtifactAttached | CheckKind::ChildrenDone | CheckKind::Custom => matches!(
            trust,
            EvidenceTrustLevel::VerifiedExternal
                | EvidenceTrustLevel::VerifiedHuman
                | EvidenceTrustLevel::KernelObserved
        ),
    };
    if allowed {
        Ok(())
    } else {
        Err(WorkRefusal::InsufficientEvidenceTrust(trust, check_kind))
    }
}

/// Whether `evidence.external_id` matches a non-blank `check.target_ref` (trimmed).
///
/// When `check.target_ref` is `None` or blank, any evidence is eligible. When `check.target_ref`
/// is non-blank, `evidence.external_id` must be present and match after trimming whitespace (with
/// GitHub PR refs compared using canonical lowercase `owner/repo` and numeric PR id).
fn target_refs_match(check: &WorkCheck, evidence: &WorkEvidence) -> bool {
    let Some(expected) = check
        .target_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return true;
    };
    let Some(actual) = evidence
        .external_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    if actual == expected {
        return true;
    }
    match (
        super::binding::parse_pr_target_ref(expected),
        super::binding::parse_pr_target_ref(actual),
    ) {
        (Some(exp_pr), Some(act_pr)) => exp_pr == act_pr,
        _ => false,
    }
}

/// Returns whether `evidence` strictly satisfies `check`.
///
/// `ArtifactAttached` proves file or link existence only and never satisfies `OwnerAccepted`,
/// `CiGreen`, or `PrMerged`. `ChildrenDone` is evaluated from live child work items rather than
/// arbitrary attached evidence.
#[must_use]
pub fn can_evidence_satisfy_check(check: &WorkCheck, evidence: &WorkEvidence) -> bool {
    if validate_evidence_trust_for_check(evidence.trust_level, check.kind).is_err() {
        return false;
    }
    if !target_refs_match(check, evidence) {
        return false;
    }
    match check.kind {
        CheckKind::PrMerged => {
            evidence.kind == EvidenceKind::Pr && evidence.state == EvidenceState::Merged
        }
        CheckKind::CiGreen => {
            if evidence.kind != EvidenceKind::CiSuite || evidence.state != EvidenceState::Passed {
                return false;
            }
            match &evidence.detail {
                EvidenceDetail::CiSuite(ci) => {
                    ci.total_count > 0
                        && ci.failed_count == 0
                        && ci.pending_count == 0
                        && ci.passed_count == ci.total_count
                }
                _ => true,
            }
        }
        CheckKind::OwnerAccepted => {
            evidence.kind == EvidenceKind::Approval && evidence.state == EvidenceState::Passed
        }
        CheckKind::ArtifactAttached => {
            evidence.kind == EvidenceKind::Artifact && evidence.state == EvidenceState::Passed
        }
        CheckKind::ChildrenDone => false,
        CheckKind::Custom => matches!(
            evidence.state,
            EvidenceState::Passed | EvidenceState::Merged
        ),
    }
}

/// Returns whether trusted `evidence` explicitly fails `check`.
#[must_use]
pub fn does_evidence_fail_check(check: &WorkCheck, evidence: &WorkEvidence) -> bool {
    if validate_evidence_trust_for_check(evidence.trust_level, check.kind).is_err() {
        return false;
    }
    if !target_refs_match(check, evidence) {
        return false;
    }
    match check.kind {
        CheckKind::PrMerged => {
            evidence.kind == EvidenceKind::Pr
                && matches!(
                    evidence.state,
                    EvidenceState::Reverted | EvidenceState::Closed
                )
        }
        CheckKind::CiGreen => {
            evidence.kind == EvidenceKind::CiSuite
                && (evidence.state == EvidenceState::Failed
                    || matches!(
                        &evidence.detail,
                        EvidenceDetail::CiSuite(ci) if ci.failed_count > 0
                    ))
        }
        CheckKind::OwnerAccepted => {
            evidence.kind == EvidenceKind::Approval && evidence.state == EvidenceState::Failed
        }
        CheckKind::ArtifactAttached => {
            evidence.kind == EvidenceKind::Artifact && evidence.state == EvidenceState::Failed
        }
        CheckKind::ChildrenDone => false,
        CheckKind::Custom => {
            matches!(
                evidence.state,
                EvidenceState::Failed | EvidenceState::Reverted
            )
        }
    }
}

/// Returns whether a check row carries valid satisfaction or waiver provenance.
///
/// Defense-in-depth guard ensuring an untrusted `Passed` row or a non-human / blank-reason
/// `Waived` row cannot bypass `DoD` evaluation.
#[must_use]
pub fn is_check_validly_satisfied(check: &WorkCheck) -> bool {
    match check.status {
        CheckStatus::Passed => check
            .satisfied_trust_level
            .is_some_and(|trust| validate_evidence_trust_for_check(trust, check.kind).is_ok()),
        CheckStatus::Waived => {
            check.satisfied_by_actor_kind == Some(ActorKind::Human)
                && check
                    .waive_reason
                    .as_deref()
                    .is_some_and(|reason| !reason.trim().is_empty())
        }
        CheckStatus::Pending | CheckStatus::Failed => false,
    }
}

/// Whether a CI check must reset from `Passed`/`Failed` back to `Pending` when the head SHA moves.
#[must_use]
pub fn should_reset_ci_check_on_sha_advance(
    previous_head_sha: Option<&str>,
    new_head_sha: &str,
) -> bool {
    let Some(prev) = previous_head_sha.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let next = new_head_sha.trim();
    !next.is_empty() && !prev.eq_ignore_ascii_case(next)
}

/// Evaluates the 4-layer Definition of Done for a work item without performing I/O.
#[must_use]
pub fn evaluate_dod(
    checks: &[WorkCheck],
    children: &[ChildWorkItem],
    actor: &WorkActor,
    manual_close_requested: bool,
) -> DodOutcome {
    let required_children: Vec<&ChildWorkItem> = children.iter().filter(|c| c.required).collect();
    let required_checks: Vec<&WorkCheck> = checks.iter().filter(|c| c.required).collect();

    let open_child_ids: Vec<i64> = required_children
        .iter()
        .filter(|child| child.stage.is_active())
        .map(|child| child.thread_id)
        .collect();
    let done_child_count = required_children
        .iter()
        .filter(|child| child.stage == WorkStatus::Done)
        .count();

    let mut pending_check_ids = Vec::new();
    let mut failed_check_ids = Vec::new();
    let mut any_parent_check_passed = false;

    for check in &required_checks {
        if check.kind == CheckKind::ChildrenDone && !required_children.is_empty() {
            if !open_child_ids.is_empty() {
                pending_check_ids.push(check.id);
            }
            continue;
        }
        match check.status {
            CheckStatus::Failed => failed_check_ids.push(check.id),
            CheckStatus::Pending => pending_check_ids.push(check.id),
            CheckStatus::Passed => {
                if is_check_validly_satisfied(check) {
                    if check.kind != CheckKind::ChildrenDone {
                        any_parent_check_passed = true;
                    }
                } else {
                    pending_check_ids.push(check.id);
                }
            }
            CheckStatus::Waived => {
                if !is_check_validly_satisfied(check) {
                    pending_check_ids.push(check.id);
                }
            }
        }
    }

    if !required_children.is_empty()
        && open_child_ids.is_empty()
        && done_child_count == 0
        && !any_parent_check_passed
    {
        return DodOutcome::AllRequiredChildrenCanceled;
    }

    if required_checks.is_empty() && required_children.is_empty() {
        return if manual_close_requested && actor.can_manual_close() {
            DodOutcome::ManualCloseAllowed
        } else {
            DodOutcome::ZeroChecksRequiresLeadOrOwner
        };
    }

    if !pending_check_ids.is_empty() || !failed_check_ids.is_empty() || !open_child_ids.is_empty() {
        return DodOutcome::Unmet {
            pending_check_ids,
            failed_check_ids,
            open_child_ids,
        };
    }

    DodOutcome::SatisfiedVerified
}

/// Whether `(from, to)` exists as a legal edge in the canonical 6-state lifecycle matrix
/// (ignoring `DoD`, shipped lock, and actor authorization guards).
#[must_use]
pub const fn is_structurally_valid_transition(from: WorkStatus, to: WorkStatus) -> bool {
    use WorkStatus::{Backlog, Canceled, Done, InReview, Todo, Working};
    matches!(
        (from, to),
        (Backlog, Todo | Working | Canceled)
            | (Todo, Backlog | Working | InReview | Done | Canceled)
            | (Working, Todo | InReview | Done | Canceled)
            | (InReview, Working | Done | Canceled)
            | (Done, InReview)
            | (Canceled, Backlog | Todo)
    )
}

/// Plans a transition from `from` to `to`, enforcing structural edges, `DoD`, pre-ship revert lock,
/// and actor authorization.
///
/// # Errors
///
/// Returns a [`WorkRefusal`] variant describing why the transition is refused.
pub fn plan_transition(
    from: WorkStatus,
    to: WorkStatus,
    is_shipped: bool,
    dod: &DodOutcome,
    actor: &WorkActor,
    manual_close_requested: bool,
) -> Result<TransitionPlan, WorkRefusal> {
    if !is_structurally_valid_transition(from, to) {
        return Err(WorkRefusal::InvalidTransition { from, to });
    }

    match (from, to) {
        (WorkStatus::Done, WorkStatus::InReview) => {
            if is_shipped {
                return Err(WorkRefusal::CannotRevertShippedItem);
            }
            if !actor.can_revert_before_ship() {
                return Err(WorkRefusal::LeadOrOwnerRequired);
            }
            Ok(TransitionPlan {
                from,
                to,
                closure_kind: None,
                event_kind: WorkEventKind::RevertedBeforeShip,
            })
        }
        (WorkStatus::Canceled, WorkStatus::Backlog | WorkStatus::Todo) => {
            if !actor.can_restore_canceled() {
                return Err(WorkRefusal::LeadOrOwnerRequired);
            }
            Ok(TransitionPlan {
                from,
                to,
                closure_kind: None,
                event_kind: WorkEventKind::StatusChanged,
            })
        }
        (_, WorkStatus::Done) => match dod {
            DodOutcome::SatisfiedVerified => Ok(TransitionPlan {
                from,
                to,
                closure_kind: Some(ClosureKind::Verified),
                event_kind: WorkEventKind::StatusChanged,
            }),
            DodOutcome::ManualCloseAllowed => {
                if manual_close_requested && actor.can_manual_close() {
                    Ok(TransitionPlan {
                        from,
                        to,
                        closure_kind: Some(ClosureKind::Manual),
                        event_kind: WorkEventKind::ManualClose,
                    })
                } else {
                    Err(WorkRefusal::ZeroChecksManualCloseRequired)
                }
            }
            DodOutcome::ZeroChecksRequiresLeadOrOwner => {
                Err(WorkRefusal::ZeroChecksManualCloseRequired)
            }
            DodOutcome::AllRequiredChildrenCanceled => {
                Err(WorkRefusal::AllRequiredChildrenCanceled)
            }
            DodOutcome::Unmet {
                pending_check_ids,
                failed_check_ids,
                open_child_ids,
            } => {
                let mut check_ids =
                    Vec::with_capacity(pending_check_ids.len() + failed_check_ids.len());
                check_ids.extend_from_slice(pending_check_ids);
                check_ids.extend_from_slice(failed_check_ids);
                if check_ids.is_empty() {
                    Err(WorkRefusal::OpenRequiredChildren {
                        child_ids: open_child_ids.clone(),
                    })
                } else {
                    Err(WorkRefusal::UnmetChecks { check_ids })
                }
            }
        },
        _ => Ok(TransitionPlan {
            from,
            to,
            closure_kind: None,
            event_kind: WorkEventKind::StatusChanged,
        }),
    }
}

/// Validates whether transitioning from `from` to `to` is allowed.
///
/// # Errors
///
/// Returns a [`WorkRefusal`] variant when the transition violates lifecycle, `DoD`, shipped-lock,
/// or actor rules.
pub fn can_transition(
    from: WorkStatus,
    to: WorkStatus,
    is_shipped: bool,
    dod: &DodOutcome,
    actor: &WorkActor,
    manual_close_requested: bool,
) -> Result<(), WorkRefusal> {
    plan_transition(from, to, is_shipped, dod, actor, manual_close_requested).map(|_| ())
}

/// Resolves a `task_done` or `status=done` request through the 4-layer `DoD` gate.
///
/// When required checks or required children are unmet, the request does not bypass `DoD` and
/// instead demotes the item to [`WorkStatus::InReview`].
///
/// # Errors
///
/// Returns [`WorkRefusal::InvalidTransition`] from non-closable stages (`Backlog`, `Done`,
/// `Canceled`), [`WorkRefusal::AllRequiredChildrenCanceled`] when every required child was
/// canceled, [`WorkRefusal::ZeroChecksManualCloseRequired`] when a 0-check item lacks lead/owner
/// manual-close authorization, or [`WorkRefusal::ManualCloseReasonRequired`] when an agent lead
/// requests a 0-check manual close without a non-blank reason.
pub fn resolve_done_request(
    from: WorkStatus,
    checks: &[WorkCheck],
    children: &[ChildWorkItem],
    actor: &WorkActor,
    manual_close_requested: bool,
    manual_close_reason: Option<&str>,
) -> Result<DoneResolution, WorkRefusal> {
    if !is_structurally_valid_transition(from, WorkStatus::Done) {
        return Err(WorkRefusal::InvalidTransition {
            from,
            to: WorkStatus::Done,
        });
    }

    match evaluate_dod(checks, children, actor, manual_close_requested) {
        DodOutcome::SatisfiedVerified => Ok(DoneResolution::Closed {
            to: WorkStatus::Done,
            closure_kind: ClosureKind::Verified,
            event_kind: WorkEventKind::StatusChanged,
        }),
        DodOutcome::ManualCloseAllowed => {
            if actor.kind == ActorKind::Agent
                && manual_close_reason.is_none_or(|reason| reason.trim().is_empty())
            {
                return Err(WorkRefusal::ManualCloseReasonRequired);
            }
            Ok(DoneResolution::Closed {
                to: WorkStatus::Done,
                closure_kind: ClosureKind::Manual,
                event_kind: WorkEventKind::ManualClose,
            })
        }
        DodOutcome::Unmet {
            pending_check_ids,
            failed_check_ids,
            open_child_ids,
        } => Ok(DoneResolution::DemotedToInReview {
            to: WorkStatus::InReview,
            already_in_review: from == WorkStatus::InReview,
            pending_check_ids,
            failed_check_ids,
            open_child_ids,
        }),
        DodOutcome::AllRequiredChildrenCanceled => Err(WorkRefusal::AllRequiredChildrenCanceled),
        DodOutcome::ZeroChecksRequiresLeadOrOwner => {
            Err(WorkRefusal::ZeroChecksManualCloseRequired)
        }
    }
}

/// Validates waiving a required check and returns the trimmed reason string.
///
/// # Errors
///
/// Returns [`WorkRefusal::OwnerRequired`] if `actor` is not a verified human owner, or
/// [`WorkRefusal::WaiveReasonRequired`] if `waive_reason` is missing or blank.
pub fn validate_check_waive(
    actor: &WorkActor,
    waive_reason: Option<&str>,
) -> Result<String, WorkRefusal> {
    if !actor.is_verified_human_owner() {
        return Err(WorkRefusal::OwnerRequired);
    }
    let Some(trimmed) = waive_reason.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(WorkRefusal::WaiveReasonRequired);
    };
    Ok(trimmed.to_owned())
}

/// Validates that `actor` may satisfy an `owner_accepted` check.
///
/// # Errors
///
/// Returns [`WorkRefusal::OwnerRequired`] if `actor` is not a verified human owner.
pub const fn validate_owner_accept(actor: &WorkActor) -> Result<(), WorkRefusal> {
    if actor.is_verified_human_owner() {
        Ok(())
    } else {
        Err(WorkRefusal::OwnerRequired)
    }
}

/// Validates a direct request to mark `check` as `Passed` and returns the effective trust level.
///
/// # Errors
///
/// Returns [`WorkRefusal::OwnerRequired`] when trying to pass `OwnerAccepted` as anyone other than
/// the verified human owner, or [`WorkRefusal::InsufficientEvidenceTrust`] when required trusted
/// evidence is absent or does not match `check`.
pub fn validate_direct_check_pass(
    actor: &WorkActor,
    check: &WorkCheck,
    evidence: Option<&WorkEvidence>,
) -> Result<EvidenceTrustLevel, WorkRefusal> {
    if check.kind == CheckKind::OwnerAccepted {
        validate_owner_accept(actor)?;
        if let Some(ev) = evidence
            && !can_evidence_satisfy_check(check, ev)
        {
            return Err(WorkRefusal::InsufficientEvidenceTrust(
                ev.trust_level,
                check.kind,
            ));
        }
        return Ok(EvidenceTrustLevel::VerifiedHuman);
    }

    let Some(ev) = evidence else {
        return Err(WorkRefusal::InsufficientEvidenceTrust(
            actor.max_evidence_trust(),
            check.kind,
        ));
    };
    validate_evidence_trust_for_check(ev.trust_level, check.kind)?;
    if !can_evidence_satisfy_check(check, ev) {
        return Err(WorkRefusal::InsufficientEvidenceTrust(
            ev.trust_level,
            check.kind,
        ));
    }
    Ok(ev.trust_level)
}

/// Validates and plans a pre-ship revert from `Done` back to `InReview`.
///
/// # Errors
///
/// Returns [`WorkRefusal::InvalidTransition`] if `current != WorkStatus::Done`,
/// [`WorkRefusal::CannotRevertShippedItem`] if `is_shipped` is true, or
/// [`WorkRefusal::LeadOrOwnerRequired`] if `actor` may not revert.
pub fn plan_pre_ship_revert(
    current: WorkStatus,
    is_shipped: bool,
    actor: &WorkActor,
    reason: Option<&str>,
) -> Result<PreShipRevertPlan, WorkRefusal> {
    if current != WorkStatus::Done {
        return Err(WorkRefusal::InvalidTransition {
            from: current,
            to: WorkStatus::InReview,
        });
    }
    if is_shipped {
        return Err(WorkRefusal::CannotRevertShippedItem);
    }
    if !actor.can_revert_before_ship() {
        return Err(WorkRefusal::LeadOrOwnerRequired);
    }
    let trimmed_reason = reason
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok(PreShipRevertPlan {
        from: WorkStatus::Done,
        to: WorkStatus::InReview,
        event_kind: WorkEventKind::RevertedBeforeShip,
        reason: trimmed_reason,
    })
}

/// Preserves an existing `first_done_at` timestamp immutably across reopens or reverts, and sets
/// it to `now_ms` only on the first transition into [`WorkStatus::Done`].
#[must_use]
pub const fn resolve_first_done_at(
    existing_first_done_at: Option<i64>,
    to: WorkStatus,
    now_ms: i64,
) -> Option<i64> {
    match (existing_first_done_at, to) {
        (Some(existing), _) => Some(existing),
        (None, WorkStatus::Done) => Some(now_ms),
        (None, _) => None,
    }
}

/// Guarded progress helper that nudges `Todo -> Working` when positive progress is recorded, and
/// never auto-advances to `Done`.
#[must_use]
pub const fn nudge_stage_for_progress(
    current: WorkStatus,
    progress: i64,
    total: i64,
) -> Option<WorkStatus> {
    if matches!(current, WorkStatus::Todo) && progress > 0 && total > 0 {
        Some(WorkStatus::Working)
    } else {
        None
    }
}

/// Validates a single assignment's principal/agent-id bijection.
///
/// # Errors
///
/// Returns [`WorkRefusal::InvalidAssignment`] when a human assignment carries an `agent_id` or an
/// agent assignment omits or blanks `agent_id`.
pub fn validate_assignment(assignment: &WorkAssignment) -> Result<(), WorkRefusal> {
    match (assignment.principal_kind, assignment.agent_id.as_deref()) {
        (PrincipalKind::Human, None) => Ok(()),
        (PrincipalKind::Human, Some(_)) => Err(WorkRefusal::InvalidAssignment {
            reason: "human assignment must not specify agent_id".to_owned(),
        }),
        (PrincipalKind::Agent, Some(id)) if !id.trim().is_empty() => Ok(()),
        (PrincipalKind::Agent, _) => Err(WorkRefusal::InvalidAssignment {
            reason: "agent assignment requires a non-blank agent_id".to_owned(),
        }),
    }
}

/// Validates bijection, at-most-one `lead` per work item, and role uniqueness across `assignments`.
///
/// # Errors
///
/// Returns [`WorkRefusal::InvalidAssignment`] if any constraint is violated.
pub fn validate_assignments(assignments: &[WorkAssignment]) -> Result<(), WorkRefusal> {
    let mut leads = BTreeSet::new();
    let mut seen_roles = BTreeSet::new();

    for assignment in assignments {
        validate_assignment(assignment)?;
        let member_key = (
            assignment.thread_id,
            assignment.principal_kind.as_str(),
            assignment.agent_id.as_deref().map_or("", str::trim),
            assignment.role.as_str(),
        );
        if !seen_roles.insert(member_key) {
            return Err(WorkRefusal::InvalidAssignment {
                reason: format!(
                    "duplicate {:?} assignment on thread {}",
                    assignment.role, assignment.thread_id
                ),
            });
        }
        if assignment.role == AssignmentRole::Lead && !leads.insert(assignment.thread_id) {
            return Err(WorkRefusal::InvalidAssignment {
                reason: format!("thread {} may have at most one lead", assignment.thread_id),
            });
        }
    }

    Ok(())
}
