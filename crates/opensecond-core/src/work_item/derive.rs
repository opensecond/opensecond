// License: PolyForm-Noncommercial-1.0.0

//! Pure derived board flags, proof rollups, and deterministic server-composed `status_line`
//! formatting backed strictly by verified state and evidence.

use super::dod::is_check_validly_satisfied;
use super::types::{
    CheckKind, CheckStatus, ChildWorkItem, CiSuiteEvidenceInfo, ClosureKind, DerivedFlags,
    EvidenceDetail, EvidenceKind, EvidenceState, EvidenceTrustLevel, MergeState, PrEvidenceInfo,
    ProofSummary, RelationDirection, RelationKind, RelationTarget, WorkCheck, WorkEvidence,
    WorkStatus,
};

/// Canonical machine-readable reason when every required child is canceled and no parent check
/// passed.
pub const NEEDS_DECISION_ALL_REQUIRED_CHILDREN_CANCELED: &str = "all_required_children_canceled";

/// Inputs for computing [`DerivedFlags`].
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent input signals for derived board flags"
)]
pub struct DeriveFlagsInput<'a> {
    /// Current canonical lifecycle stage of the work item.
    pub stage: WorkStatus,
    /// Whether the item has an open decision or action request.
    pub has_open_decision_or_action: bool,
    /// Whether an approval request is pending on the item.
    pub has_pending_approval_request: bool,
    /// Whether any plan step is currently blocked.
    pub has_blocked_plan_step: bool,
    /// Optional reason for the blocked plan step.
    pub blocked_plan_step_reason: Option<&'a str>,
    /// Optional timestamp (epoch ms) when the plan step became blocked.
    pub blocked_plan_step_since_ms: Option<i64>,
    /// Whether a required external connection has an open outage.
    pub has_open_connection_outage: bool,
    /// Optional reason for the connection outage.
    pub connection_outage_reason: Option<&'a str>,
    /// Optional timestamp (epoch ms) when the connection outage began.
    pub connection_outage_since_ms: Option<i64>,
    /// Whether release-build tracking is enabled for this item's target repository.
    pub build_tracking_enabled: bool,
    /// Whether the item's lead is human or unavailable (escalating `needs_decision` to owner).
    pub lead_is_human_or_unavailable: bool,
    /// Checks attached to the work item.
    pub checks: &'a [WorkCheck],
    /// Direct child items of the work item.
    pub children: &'a [ChildWorkItem],
    /// Evidence records attached to the work item.
    pub evidence: &'a [WorkEvidence],
    /// Incoming and outgoing relations attached to the work item.
    pub relations: &'a [RelationTarget],
}

/// Inputs for composing the deterministic single-line status summary.
#[derive(Clone, Debug)]
pub struct StatusLineInput<'a> {
    /// Current canonical lifecycle stage.
    pub stage: WorkStatus,
    /// Closure kind when `stage == WorkStatus::Done`.
    pub closure_kind: Option<ClosureKind>,
    /// Derived flags computed by [`derive_flags`].
    pub flags: &'a DerivedFlags,
    /// Proof rollup computed by [`summarize_proof`].
    pub proof: &'a ProofSummary,
    /// Checks attached to the work item.
    pub checks: &'a [WorkCheck],
    /// Direct child items of the work item.
    pub children: &'a [ChildWorkItem],
    /// Evidence records attached to the work item.
    pub evidence: &'a [WorkEvidence],
}

fn all_required_children_canceled(checks: &[WorkCheck], children: &[ChildWorkItem]) -> bool {
    let mut required_count = 0usize;
    let mut canceled_count = 0usize;
    for child in children {
        if child.required {
            required_count += 1;
            if child.stage == WorkStatus::Canceled {
                canceled_count += 1;
            }
        }
    }
    if required_count == 0 || canceled_count != required_count {
        return false;
    }
    let any_parent_check_passed = checks.iter().any(|check| {
        check.required
            && check.kind != CheckKind::ChildrenDone
            && check.status == CheckStatus::Passed
            && is_check_validly_satisfied(check)
    });
    !any_parent_check_passed
}

fn latest_shipped_evidence(evidence: &[WorkEvidence]) -> Option<&WorkEvidence> {
    evidence
        .iter()
        .filter(|ev| {
            ev.trust_level != EvidenceTrustLevel::UnverifiedClaim
                && ev.state == EvidenceState::Passed
                && matches!(ev.kind, EvidenceKind::InBuild | EvidenceKind::Deployed)
        })
        .max_by_key(|ev| (ev.observed_at_ms, ev.id))
}

fn format_shipped_label(ev: &WorkEvidence) -> String {
    match (&ev.kind, &ev.detail) {
        (EvidenceKind::InBuild, EvidenceDetail::Build(build)) => {
            let number = build.build_number.trim();
            if number.is_empty() {
                "In a build".to_owned()
            } else {
                format!("In build {number}")
            }
        }
        (EvidenceKind::Deployed, EvidenceDetail::Build(build)) => {
            if let Some(tag) = build
                .release_tag
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                format!("Deployed {tag}")
            } else {
                let number = build.build_number.trim();
                if number.is_empty() {
                    "Deployed".to_owned()
                } else {
                    format!("Deployed build {number}")
                }
            }
        }
        (EvidenceKind::InBuild, _) => "In a build".to_owned(),
        (EvidenceKind::Deployed, _) => "Deployed".to_owned(),
        _ => String::new(),
    }
}

fn check_display_label(check: &WorkCheck) -> String {
    let label = check.label.trim();
    if !label.is_empty() {
        return label.to_owned();
    }
    match check.kind {
        CheckKind::ChildrenDone => "Required items".to_owned(),
        CheckKind::PrMerged => "PR merge".to_owned(),
        CheckKind::CiGreen => "Checks".to_owned(),
        CheckKind::OwnerAccepted => "Owner acceptance".to_owned(),
        CheckKind::ArtifactAttached => "Artifact".to_owned(),
        CheckKind::Custom => "Check".to_owned(),
    }
}

fn to_u32(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Derives non-stored board flags (`needs_you`, `needs_decision`, `blocked`, `is_shipped`,
/// `build_label`, `shipped_label`, and `regression_found`) from canonical state and verified
/// evidence.
#[must_use]
pub fn derive_flags(input: &DeriveFlagsInput<'_>) -> DerivedFlags {
    let needs_decision =
        input.stage.is_active() && all_required_children_canceled(input.checks, input.children);
    let needs_decision_reason =
        needs_decision.then(|| NEEDS_DECISION_ALL_REQUIRED_CHILDREN_CANCELED.to_owned());

    let has_pending_required_owner_accepted = input.checks.iter().any(|check| {
        check.required
            && check.kind == CheckKind::OwnerAccepted
            && (check.status == CheckStatus::Pending
                || (matches!(check.status, CheckStatus::Passed | CheckStatus::Waived)
                    && !is_check_validly_satisfied(check)))
    });

    let needs_you = input.stage.is_active()
        && (input.has_open_decision_or_action
            || input.has_pending_approval_request
            || (input.stage == WorkStatus::InReview && has_pending_required_owner_accepted)
            || (needs_decision && input.lead_is_human_or_unavailable));

    let (blocked, blocked_reason, blocked_since_ms) = if input.stage.is_active() {
        if let Some(blocker) = input
            .relations
            .iter()
            .filter(|rel| {
                rel.stage.is_active()
                    && matches!(
                        (rel.direction, rel.kind),
                        (RelationDirection::Outgoing, RelationKind::DependsOn)
                            | (RelationDirection::Incoming, RelationKind::Blocks)
                    )
            })
            .min_by_key(|rel| (rel.created_at_ms, rel.thread_id))
        {
            (
                true,
                Some(format!("Starts after {}", blocker.key)),
                Some(blocker.created_at_ms),
            )
        } else if let Some(failed_check) = input
            .checks
            .iter()
            .filter(|check| check.required && check.status == CheckStatus::Failed)
            .min_by_key(|check| check.id)
        {
            (true, Some(check_display_label(failed_check)), None)
        } else if input.has_blocked_plan_step {
            let reason = input
                .blocked_plan_step_reason
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Plan step blocked");
            (
                true,
                Some(reason.to_owned()),
                input.blocked_plan_step_since_ms,
            )
        } else if input.has_open_connection_outage {
            let reason = input
                .connection_outage_reason
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Connection unavailable");
            (
                true,
                Some(reason.to_owned()),
                input.connection_outage_since_ms,
            )
        } else {
            (false, None, None)
        }
    } else {
        (false, None, None)
    };

    let (is_shipped, shipped_label, build_label) =
        if let Some(ev) = latest_shipped_evidence(input.evidence) {
            let label = format_shipped_label(ev);
            let shipped = Some(label.clone());
            let build = input.build_tracking_enabled.then_some(label);
            (true, shipped, build)
        } else {
            let build = (input.stage == WorkStatus::Done && input.build_tracking_enabled)
                .then(|| "Not in a build yet".to_owned());
            (false, None, build)
        };

    let regression_found = input.relations.iter().any(|rel| {
        rel.direction == RelationDirection::Incoming && rel.kind == RelationKind::RegressionOf
    });

    DerivedFlags {
        needs_you,
        needs_decision,
        needs_decision_reason,
        blocked,
        blocked_reason,
        blocked_since_ms,
        is_shipped,
        build_label,
        shipped_label,
        regression_found,
    }
}

fn latest_verified_pr(evidence: &[WorkEvidence]) -> Option<(&WorkEvidence, &PrEvidenceInfo)> {
    evidence
        .iter()
        .filter(|ev| {
            ev.trust_level == EvidenceTrustLevel::VerifiedExternal && ev.kind == EvidenceKind::Pr
        })
        .max_by_key(|ev| (ev.observed_at_ms, ev.id))
        .and_then(|ev| match &ev.detail {
            EvidenceDetail::Pr(pr) => Some((ev, pr)),
            _ => None,
        })
}

fn latest_verified_ci(evidence: &[WorkEvidence]) -> Option<&CiSuiteEvidenceInfo> {
    let expected_head_sha = latest_verified_pr(evidence)
        .and_then(|(_, pr)| pr.head_sha.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    evidence
        .iter()
        .filter(|ev| {
            ev.trust_level == EvidenceTrustLevel::VerifiedExternal
                && ev.kind == EvidenceKind::CiSuite
        })
        .filter(|ev| match (expected_head_sha, &ev.detail) {
            (Some(pr_sha), EvidenceDetail::CiSuite(ci)) => {
                ci.head_sha.trim().eq_ignore_ascii_case(pr_sha)
            }
            (Some(_), _) => false,
            (None, _) => true,
        })
        .max_by_key(|ev| (ev.observed_at_ms, ev.id))
        .and_then(|ev| match &ev.detail {
            EvidenceDetail::CiSuite(ci) => Some(ci),
            _ => None,
        })
}

fn format_ci_status(ci: &CiSuiteEvidenceInfo) -> String {
    if ci.failed_count > 0 {
        format!("Checks failed, {} of {}", ci.failed_count, ci.total_count)
    } else if ci.pending_count > 0 {
        format!("Checks running, {} of {}", ci.passed_count, ci.total_count)
    } else if ci.total_count > 0 && ci.passed_count == ci.total_count {
        format!("Checks pass, {} of {}", ci.passed_count, ci.total_count)
    } else {
        "Checks pending".to_owned()
    }
}

fn format_pr_status(pr: &PrEvidenceInfo, state: EvidenceState) -> String {
    match pr.merge_state {
        MergeState::InMergeQueue => match pr.merge_queue_position {
            Some(pos) => format!("PR #{}, {} in merge queue", pr.number, format_ordinal(pos)),
            None => format!("PR #{}, in merge queue", pr.number),
        },
        MergeState::AutoMergeEnabled => format!("PR #{}, auto-merge enabled", pr.number),
        MergeState::Approved => format!("PR #{}, ready to merge", pr.number),
        MergeState::ChecksRunning => format!("PR #{}, checks running", pr.number),
        MergeState::ChecksFailed => format!("PR #{}, checks failed", pr.number),
        MergeState::Draft => format!("PR #{} (draft)", pr.number),
        MergeState::Merged => format!("PR #{} merged", pr.number),
        MergeState::Closed => format!("PR #{} closed", pr.number),
        MergeState::Reverted => format!("PR #{} reverted", pr.number),
        MergeState::Open => match state {
            EvidenceState::Merged => format!("PR #{} merged", pr.number),
            EvidenceState::Closed => format!("PR #{} closed", pr.number),
            EvidenceState::Reverted => format!("PR #{} reverted", pr.number),
            _ => format!("PR #{}, waiting for review", pr.number),
        },
    }
}

/// Formats a positive integer as an English ordinal (for example `1 -> "1st"`, `2 -> "2nd"`,
/// `11 -> "11th"`, `23 -> "23rd"`).
#[must_use]
pub fn format_ordinal(n: u32) -> String {
    let suffix = match n % 100 {
        11..=13 => "th",
        _ => match n % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        },
    };
    format!("{n}{suffix}")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EffectiveCheckState {
    Passed,
    Failed,
    Waived,
    Pending,
}

fn effective_check_state(
    check: &WorkCheck,
    children_required_total: usize,
    children_done: usize,
    children_open: usize,
) -> EffectiveCheckState {
    if check.kind == CheckKind::ChildrenDone && children_required_total > 0 {
        return match check.status {
            CheckStatus::Failed => EffectiveCheckState::Failed,
            CheckStatus::Waived if is_check_validly_satisfied(check) => EffectiveCheckState::Waived,
            _ if children_open == 0 && children_done > 0 => EffectiveCheckState::Passed,
            _ => EffectiveCheckState::Pending,
        };
    }

    match check.status {
        CheckStatus::Passed if is_check_validly_satisfied(check) => EffectiveCheckState::Passed,
        CheckStatus::Failed => EffectiveCheckState::Failed,
        CheckStatus::Waived if is_check_validly_satisfied(check) => EffectiveCheckState::Waived,
        CheckStatus::Pending | CheckStatus::Passed | CheckStatus::Waived => {
            EffectiveCheckState::Pending
        }
    }
}

/// Computes rollup proof counts and the next missing proof description from checks, children, and
/// verified evidence.
#[must_use]
pub fn summarize_proof(
    checks: &[WorkCheck],
    children: &[ChildWorkItem],
    evidence: &[WorkEvidence],
) -> ProofSummary {
    let mut children_required_total = 0usize;
    let mut children_done = 0usize;
    let mut children_canceled = 0usize;
    let mut children_open = 0usize;

    for child in children {
        if !child.required {
            continue;
        }
        children_required_total += 1;
        match child.stage {
            WorkStatus::Done => children_done += 1,
            WorkStatus::Canceled => children_canceled += 1,
            _ => children_open += 1,
        }
    }

    let mut required_total = 0usize;
    let mut required_passed = 0usize;
    let mut required_failed = 0usize;
    let mut required_waived = 0usize;

    for check in checks {
        if !check.required {
            continue;
        }
        required_total += 1;
        match effective_check_state(check, children_required_total, children_done, children_open) {
            EffectiveCheckState::Passed => required_passed += 1,
            EffectiveCheckState::Failed => required_failed += 1,
            EffectiveCheckState::Waived => required_waived += 1,
            EffectiveCheckState::Pending => {}
        }
    }

    let next_missing_proof = if all_required_children_canceled(checks, children) {
        Some("Decision needed: all required items canceled".to_owned())
    } else if let Some(failed) = checks
        .iter()
        .filter(|check| {
            check.required
                && effective_check_state(
                    check,
                    children_required_total,
                    children_done,
                    children_open,
                ) == EffectiveCheckState::Failed
        })
        .min_by_key(|check| check.id)
    {
        if failed.kind == CheckKind::CiGreen
            && let Some(ci) = latest_verified_ci(evidence)
            && ci.failed_count > 0
            && ci.total_count > 0
        {
            Some(format_ci_status(ci))
        } else {
            Some(format!("{} failed", check_display_label(failed)))
        }
    } else if let Some(pending) = checks
        .iter()
        .filter(|check| {
            check.required
                && effective_check_state(
                    check,
                    children_required_total,
                    children_done,
                    children_open,
                ) == EffectiveCheckState::Pending
        })
        .min_by_key(|check| check.id)
    {
        Some(match pending.kind {
            CheckKind::PrMerged => "Waiting for PR merge".to_owned(),
            CheckKind::CiGreen => "Waiting for checks".to_owned(),
            CheckKind::OwnerAccepted => "Waiting for owner acceptance".to_owned(),
            CheckKind::ArtifactAttached => "Waiting for artifact".to_owned(),
            CheckKind::ChildrenDone => {
                if children_open > 0 {
                    format!("{children_open} of {children_required_total} items open")
                } else {
                    "Waiting for required items".to_owned()
                }
            }
            CheckKind::Custom => format!("Waiting for {}", check_display_label(pending)),
        })
    } else if children_open > 0 {
        Some(format!(
            "{children_open} of {children_required_total} items open"
        ))
    } else {
        None
    };

    ProofSummary {
        required_total: to_u32(required_total),
        required_passed: to_u32(required_passed),
        required_failed: to_u32(required_failed),
        required_waived: to_u32(required_waived),
        children_required_total: to_u32(children_required_total),
        children_done: to_u32(children_done),
        children_canceled: to_u32(children_canceled),
        next_missing_proof,
    }
}

fn push_unique(parts: &mut Vec<String>, segment: String) {
    if !segment.is_empty() && !parts.iter().any(|existing| existing == &segment) {
        parts.push(segment);
    }
}

fn push_verified_pr_and_ci(
    parts: &mut Vec<String>,
    pr: Option<(&WorkEvidence, &PrEvidenceInfo)>,
    ci: Option<&CiSuiteEvidenceInfo>,
) {
    if let Some((ev, info)) = pr {
        let omit_redundant_checks_state = ci.is_some()
            && matches!(
                info.merge_state,
                MergeState::ChecksRunning | MergeState::ChecksFailed
            );
        if omit_redundant_checks_state {
            push_unique(parts, format!("PR #{}", info.number));
        } else {
            push_unique(parts, format_pr_status(info, ev.state));
        }
    }
    if let Some(ci_info) = ci {
        push_unique(parts, format_ci_status(ci_info));
    }
}

fn needs_all_canceled_decision(flags: &DerivedFlags) -> bool {
    flags.needs_decision
        && flags.needs_decision_reason.as_deref()
            == Some(NEEDS_DECISION_ALL_REQUIRED_CHILDREN_CANCELED)
}

fn push_blocker_if_present(parts: &mut Vec<String>, flags: &DerivedFlags) {
    if flags.blocked
        && let Some(reason) = flags.blocked_reason.as_deref()
    {
        push_unique(parts, reason.to_owned());
    }
}

fn verified_pr_merge_counts(evidence: &[WorkEvidence]) -> Option<(usize, usize)> {
    let mut latest_by_pr: std::collections::BTreeMap<(String, u64), &WorkEvidence> =
        std::collections::BTreeMap::new();
    for ev in evidence {
        if ev.trust_level != EvidenceTrustLevel::VerifiedExternal || ev.kind != EvidenceKind::Pr {
            continue;
        }
        let EvidenceDetail::Pr(info) = &ev.detail else {
            continue;
        };
        let key = (info.repo.trim().to_ascii_lowercase(), info.number);
        let replace = latest_by_pr
            .get(&key)
            .is_none_or(|prev| (ev.observed_at_ms, ev.id) >= (prev.observed_at_ms, prev.id));
        if replace {
            latest_by_pr.insert(key, ev);
        }
    }
    let mut total = 0usize;
    let mut merged = 0usize;
    for ev in latest_by_pr.into_values() {
        let EvidenceDetail::Pr(info) = &ev.detail else {
            continue;
        };
        if ev.state == EvidenceState::Reverted || info.merge_state == MergeState::Reverted {
            continue;
        }
        total += 1;
        if ev.state == EvidenceState::Merged || info.merge_state == MergeState::Merged {
            merged += 1;
        }
    }
    (total > 1).then_some((merged, total))
}

fn compose_done_status(
    input: &StatusLineInput<'_>,
    pr: Option<(&WorkEvidence, &PrEvidenceInfo)>,
    parts: &mut Vec<String>,
) {
    let base = if input.closure_kind == Some(ClosureKind::Manual) {
        "Closed manually".to_owned()
    } else if let Some((merged, total)) = verified_pr_merge_counts(input.evidence)
        && merged > 0
    {
        format!("{merged} of {total} merged")
    } else if let Some((ev, info)) = pr
        && (ev.state == EvidenceState::Merged || info.merge_state == MergeState::Merged)
    {
        format!("PR #{} merged", info.number)
    } else {
        "Done".to_owned()
    };
    push_unique(parts, base);
    if let Some(label) = input
        .flags
        .build_label
        .as_deref()
        .or(input.flags.shipped_label.as_deref())
    {
        push_unique(parts, label.to_owned());
    }
    if input.flags.regression_found {
        push_unique(parts, "Regression found".to_owned());
    }
}

fn compose_active_status(
    input: &StatusLineInput<'_>,
    pr: Option<(&WorkEvidence, &PrEvidenceInfo)>,
    ci: Option<&CiSuiteEvidenceInfo>,
    parts: &mut Vec<String>,
) {
    if needs_all_canceled_decision(input.flags) {
        push_unique(
            parts,
            "Needs decision: all required items canceled".to_owned(),
        );
        return;
    }
    push_blocker_if_present(parts, input.flags);

    match input.stage {
        WorkStatus::InReview => {
            if let Some((merged, total)) = verified_pr_merge_counts(input.evidence) {
                push_unique(parts, format!("{merged} of {total} merged"));
            }
            push_verified_pr_and_ci(parts, pr, ci);
            if let Some(missing) = input.proof.next_missing_proof.as_deref()
                && (parts.is_empty() || missing == "Waiting for owner acceptance")
            {
                push_unique(parts, missing.to_owned());
            }
            if parts.is_empty() {
                push_unique(parts, "In review".to_owned());
            }
        }
        WorkStatus::Working => {
            if pr.is_some() || ci.is_some() {
                push_verified_pr_and_ci(parts, pr, ci);
            } else if input.proof.children_required_total > 0 {
                push_unique(
                    parts,
                    format!(
                        "{} of {} items done",
                        input.proof.children_done, input.proof.children_required_total
                    ),
                );
            } else if input.proof.required_total > 0 {
                let satisfied = input
                    .proof
                    .required_passed
                    .saturating_add(input.proof.required_waived);
                push_unique(
                    parts,
                    format!(
                        "{satisfied} of {} checks passed",
                        input.proof.required_total
                    ),
                );
            }
            if parts.is_empty() {
                push_unique(parts, "Working".to_owned());
            }
        }
        WorkStatus::Todo => {
            if parts.is_empty() {
                if input.proof.children_required_total > 0 {
                    push_unique(
                        parts,
                        format!("To do · {} items", input.proof.children_required_total),
                    );
                } else {
                    push_unique(parts, "To do".to_owned());
                }
            }
        }
        WorkStatus::Backlog => {
            if parts.is_empty() {
                push_unique(parts, "Backlog".to_owned());
            }
        }
        WorkStatus::Done | WorkStatus::Canceled => {}
    }
}

/// Composes a deterministic single-line status summary strictly from canonical stage, checks,
/// children, derived flags, and verified evidence.
///
/// Unverified claims are never surfaced as merge, CI, build, or acceptance proof.
#[must_use]
pub fn compose_status_line(input: &StatusLineInput<'_>) -> String {
    let pr = latest_verified_pr(input.evidence);
    let ci = latest_verified_ci(input.evidence);
    let mut parts: Vec<String> = Vec::new();

    match input.stage {
        WorkStatus::Done => compose_done_status(input, pr, &mut parts),
        WorkStatus::Canceled => push_unique(&mut parts, "Canceled".to_owned()),
        WorkStatus::InReview | WorkStatus::Working | WorkStatus::Todo | WorkStatus::Backlog => {
            compose_active_status(input, pr, ci, &mut parts);
        }
    }

    let _ = (input.checks, input.children);
    parts.join(" · ")
}
