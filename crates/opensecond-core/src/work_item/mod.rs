// License: PolyForm-Noncommercial-1.0.0

//! Pure zero-I/O work-item lifecycle state machine, 4-layer Definition-of-Done (`DoD`) evaluator,
//! trust-level guards, symmetric dependency cycle detection, DAG finish-line ordering, derived
//! board flags, and deterministic status-line composition.

mod binding;
mod derive;
mod dod;
mod relations;
mod types;

#[cfg(test)]
mod tests;

pub use binding::{
    CiCheckRunSample, CommitStatusSample, PrMergeStateInput, aggregate_ci_counts,
    canonicalize_github_repo, extract_reverted_commit_shas, extract_unique_issue_key,
    format_pr_target_ref, parse_pr_target_ref, parse_thread_trailer,
    parse_worktree_branch_thread_id, resolve_pr_merge_state,
};

pub use derive::{
    DeriveFlagsInput, NEEDS_DECISION_ALL_REQUIRED_CHILDREN_CANCELED, StatusLineInput,
    compose_status_line, derive_flags, format_ordinal, summarize_proof,
};
pub use dod::{
    DoneResolution, PreShipRevertPlan, TransitionPlan, can_evidence_satisfy_check, can_transition,
    does_evidence_fail_check, evaluate_dod, is_check_validly_satisfied,
    is_structurally_valid_transition, nudge_stage_for_progress, plan_pre_ship_revert,
    plan_transition, resolve_done_request, resolve_first_done_at,
    should_reset_ci_check_on_sha_advance, validate_assignment, validate_assignments,
    validate_check_waive, validate_direct_check_pass, validate_evidence_trust_for_check,
    validate_owner_accept,
};
pub use relations::{
    finish_line_stage_rank, sort_finish_line_children, sort_finish_line_children_with_relations,
    validate_relation_acyclic,
};
pub use types::{
    ActorKind, AssignmentRole, BuildEvidenceInfo, CheckKind, CheckStatus, ChildWorkItem,
    CiSuiteEvidenceInfo, ClosureKind, DerivedFlags, DodOutcome, EvidenceDetail, EvidenceKind,
    EvidenceState, EvidenceTrustLevel, MergeState, PrEvidenceInfo, PrincipalKind, ProofSummary,
    RelationDirection, RelationEdge, RelationKind, RelationTarget, TrustLevel, WorkActor,
    WorkAssignment, WorkCheck, WorkEventKind, WorkEvidence, WorkKind, WorkRefusal, WorkStatus,
};
