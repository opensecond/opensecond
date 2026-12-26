// License: PolyForm-Noncommercial-1.0.0

//! Unit and deterministic property tests for the pure `work_item` state machine, 4-layer `DoD`
//! evaluator, trust guards, relation cycle detection, DAG sorting, derived flags, and status line.

use std::collections::BTreeMap;

use super::*;
use crate::task::Status as LegacyStatus;

fn check(id: i64, kind: CheckKind, required: bool, status: CheckStatus) -> WorkCheck {
    WorkCheck {
        id,
        kind,
        label: kind.as_str().to_owned(),
        target_ref: None,
        required,
        status,
        satisfied_by_evidence_id: None,
        satisfied_trust_level: None,
        satisfied_by_actor_kind: None,
        waive_reason: None,
    }
}

fn passed_check(id: i64, kind: CheckKind, trust: EvidenceTrustLevel) -> WorkCheck {
    WorkCheck {
        satisfied_by_evidence_id: Some(id * 10),
        satisfied_trust_level: Some(trust),
        satisfied_by_actor_kind: Some(match trust {
            EvidenceTrustLevel::VerifiedHuman => ActorKind::Human,
            EvidenceTrustLevel::VerifiedExternal => ActorKind::Plugin,
            EvidenceTrustLevel::KernelObserved => ActorKind::System,
            EvidenceTrustLevel::UnverifiedClaim => ActorKind::Agent,
        }),
        ..check(id, kind, true, CheckStatus::Passed)
    }
}

fn waived_check(id: i64, kind: CheckKind, actor: ActorKind, reason: &str) -> WorkCheck {
    WorkCheck {
        satisfied_by_actor_kind: Some(actor),
        waive_reason: Some(reason.to_owned()),
        ..check(id, kind, true, CheckStatus::Waived)
    }
}

fn child(id: i64, key: &str, stage: WorkStatus, required: bool, deps: Vec<i64>) -> ChildWorkItem {
    ChildWorkItem {
        thread_id: id,
        key: key.to_owned(),
        title: format!("Item {key}"),
        stage,
        required,
        depends_on_child_ids: deps,
    }
}

fn evidence(
    id: i64,
    kind: EvidenceKind,
    state: EvidenceState,
    trust: EvidenceTrustLevel,
    observed_at_ms: i64,
    detail: EvidenceDetail,
) -> WorkEvidence {
    WorkEvidence {
        id,
        thread_id: 100,
        kind,
        external_uri: format!("https://example.com/evidence/{id}"),
        external_id: None,
        commit_sha: None,
        state,
        trust_level: trust,
        source_plugin: "test-plugin".to_owned(),
        observed_at_ms,
        detail,
    }
}

fn relation_target(
    kind: RelationKind,
    direction: RelationDirection,
    thread_id: i64,
    key: &str,
    stage: WorkStatus,
    created_at_ms: i64,
) -> RelationTarget {
    RelationTarget {
        kind,
        direction,
        thread_id,
        key: key.to_owned(),
        stage,
        note: None,
        created_at_ms,
    }
}

fn base_flags_input<'a>(
    stage: WorkStatus,
    checks: &'a [WorkCheck],
    children: &'a [ChildWorkItem],
    ev: &'a [WorkEvidence],
    relations: &'a [RelationTarget],
) -> DeriveFlagsInput<'a> {
    DeriveFlagsInput {
        stage,
        has_open_decision_or_action: false,
        has_pending_approval_request: false,
        has_blocked_plan_step: false,
        blocked_plan_step_reason: None,
        blocked_plan_step_since_ms: None,
        has_open_connection_outage: false,
        connection_outage_reason: None,
        connection_outage_since_ms: None,
        build_tracking_enabled: false,
        lead_is_human_or_unavailable: false,
        checks,
        children,
        evidence: ev,
        relations,
    }
}

fn lcg_next(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state
}

#[test]
fn enum_strings_and_displays_round_trip() {
    macro_rules! check_enum {
        ($ty:ty) => {
            for variant in <$ty>::ALL {
                let raw = variant.as_str();
                assert_eq!(<$ty>::parse(raw), Some(variant));
                assert_eq!(variant.to_string(), raw);
            }
            assert_eq!(<$ty>::parse("not_a_real_variant"), None);
        };
    }

    check_enum!(WorkStatus);
    check_enum!(WorkKind);
    check_enum!(ClosureKind);
    check_enum!(AssignmentRole);
    check_enum!(PrincipalKind);
    check_enum!(CheckKind);
    check_enum!(CheckStatus);
    check_enum!(EvidenceKind);
    check_enum!(EvidenceState);
    check_enum!(EvidenceTrustLevel);
    check_enum!(RelationKind);
    check_enum!(RelationDirection);
    check_enum!(WorkEventKind);
    check_enum!(ActorKind);
    check_enum!(MergeState);

    assert_eq!(
        TrustLevel::VerifiedExternal,
        EvidenceTrustLevel::VerifiedExternal
    );
}

#[test]
fn work_kind_board_and_finish_line_membership() {
    assert!(WorkKind::Issue.appears_on_board());
    assert!(!WorkKind::Issue.renders_in_parent_finish_line());

    for non_board in [
        WorkKind::Subtask,
        WorkKind::PersonalTodo,
        WorkKind::Finding,
        WorkKind::SessionTask,
    ] {
        assert!(!non_board.appears_on_board());
    }

    assert!(WorkKind::Subtask.renders_in_parent_finish_line());
    assert!(WorkKind::Finding.renders_in_parent_finish_line());
    assert!(!WorkKind::PersonalTodo.renders_in_parent_finish_line());
    assert!(!WorkKind::SessionTask.renders_in_parent_finish_line());
}

#[test]
fn legacy_status_conversion_and_dual_write_invariants() {
    assert_eq!(
        WorkStatus::Backlog.legacy_status_for_dual_write(false, false),
        LegacyStatus::Todo
    );
    assert_eq!(
        WorkStatus::Todo.legacy_status_for_dual_write(true, true),
        LegacyStatus::Todo
    );
    assert_eq!(
        WorkStatus::Working.legacy_status_for_dual_write(true, false),
        LegacyStatus::Working
    );
    assert_eq!(
        WorkStatus::Working.legacy_status_for_dual_write(true, true),
        LegacyStatus::Waiting
    );
    assert_eq!(
        WorkStatus::InReview.legacy_status_for_dual_write(false, true),
        LegacyStatus::Working
    );
    assert_eq!(
        WorkStatus::InReview.legacy_status_for_dual_write(true, true),
        LegacyStatus::Waiting
    );
    assert_eq!(
        WorkStatus::Done.legacy_status_for_dual_write(true, true),
        LegacyStatus::Done
    );
    assert_eq!(
        WorkStatus::Canceled.legacy_status_for_dual_write(true, true),
        LegacyStatus::Canceled
    );

    assert_eq!(
        WorkStatus::from_legacy_status(LegacyStatus::Waiting, false),
        WorkStatus::Working
    );
    assert_eq!(
        WorkStatus::from_legacy_status(LegacyStatus::Waiting, true),
        WorkStatus::InReview
    );
    assert_eq!(
        WorkStatus::from_legacy_status(LegacyStatus::Todo, false),
        WorkStatus::Todo
    );
    assert_eq!(
        WorkStatus::from_legacy_status(LegacyStatus::Done, false),
        WorkStatus::Done
    );
    assert_eq!(
        WorkStatus::from_legacy_status(LegacyStatus::Canceled, false),
        WorkStatus::Canceled
    );

    assert!(WorkStatus::Todo.is_board_column());
    assert!(WorkStatus::Working.is_board_column());
    assert!(WorkStatus::InReview.is_board_column());
    assert!(WorkStatus::Done.is_board_column());
    assert!(!WorkStatus::Backlog.is_board_column());
    assert!(!WorkStatus::Canceled.is_board_column());
}

#[cfg(feature = "serde")]
#[test]
fn serde_wire_format_round_trips() {
    let status_json = serde_json::to_string(&WorkStatus::InReview).unwrap();
    assert_eq!(status_json, "\"in_review\"");
    assert_eq!(
        serde_json::from_str::<WorkStatus>(&status_json).unwrap(),
        WorkStatus::InReview
    );

    let trust_json = serde_json::to_string(&EvidenceTrustLevel::VerifiedHuman).unwrap();
    assert_eq!(trust_json, "\"verified_human\"");

    let proof = ProofSummary {
        required_total: 3,
        required_passed: 2,
        required_failed: 0,
        required_waived: 0,
        children_required_total: 1,
        children_done: 1,
        children_canceled: 0,
        next_missing_proof: Some("Waiting for owner acceptance".to_owned()),
    };
    let proof_json = serde_json::to_value(&proof).unwrap();
    assert_eq!(proof_json["requiredTotal"], 3);
    assert_eq!(
        proof_json["nextMissingProof"],
        "Waiting for owner acceptance"
    );
    assert_eq!(
        serde_json::from_value::<ProofSummary>(proof_json).unwrap(),
        proof
    );

    let detail = EvidenceDetail::Pr(PrEvidenceInfo {
        repo: "example/repo".to_owned(),
        number: 212,
        head_sha: Some("abcdef1".to_owned()),
        merge_commit_sha: None,
        merge_state: MergeState::InMergeQueue,
        merge_queue_position: Some(2),
    });
    let ev = evidence(
        1,
        EvidenceKind::Pr,
        EvidenceState::Pending,
        EvidenceTrustLevel::VerifiedExternal,
        1_000,
        detail,
    );
    let ev_json = serde_json::to_string(&ev).unwrap();
    assert!(ev_json.contains("\"in_merge_queue\""));
    assert!(ev_json.contains("\"mergeQueuePosition\":2"));
    assert_eq!(serde_json::from_str::<WorkEvidence>(&ev_json).unwrap(), ev);
}

fn assert_transition_outcome(
    from: WorkStatus,
    to: WorkStatus,
    is_shipped: bool,
    dod: &DodOutcome,
    actor: &WorkActor,
    manual_requested: bool,
) {
    let res = plan_transition(from, to, is_shipped, dod, actor, manual_requested);
    assert_eq!(
        res.is_ok(),
        can_transition(from, to, is_shipped, dod, actor, manual_requested).is_ok()
    );

    if !is_structurally_valid_transition(from, to) {
        assert_eq!(res, Err(WorkRefusal::InvalidTransition { from, to }));
        return;
    }

    match (from, to) {
        (WorkStatus::Done, WorkStatus::InReview) => {
            if is_shipped {
                assert_eq!(res, Err(WorkRefusal::CannotRevertShippedItem));
            } else if actor.can_revert_before_ship() {
                let plan = res.unwrap();
                assert_eq!(plan.event_kind, WorkEventKind::RevertedBeforeShip);
                assert_eq!(plan.closure_kind, None);
            } else {
                assert_eq!(res, Err(WorkRefusal::LeadOrOwnerRequired));
            }
        }
        (WorkStatus::Canceled, WorkStatus::Backlog | WorkStatus::Todo) => {
            if actor.can_restore_canceled() {
                assert_eq!(res.unwrap().event_kind, WorkEventKind::StatusChanged);
            } else {
                assert_eq!(res, Err(WorkRefusal::LeadOrOwnerRequired));
            }
        }
        (_, WorkStatus::Done) => assert_done_transition_outcome(res, dod, actor, manual_requested),
        _ => {
            let plan = res.unwrap();
            assert_eq!(plan.closure_kind, None);
            assert_eq!(plan.event_kind, WorkEventKind::StatusChanged);
        }
    }
}

fn assert_done_transition_outcome(
    res: Result<TransitionPlan, WorkRefusal>,
    dod: &DodOutcome,
    actor: &WorkActor,
    manual_requested: bool,
) {
    match dod {
        DodOutcome::SatisfiedVerified => {
            let plan = res.unwrap();
            assert_eq!(plan.closure_kind, Some(ClosureKind::Verified));
            assert_eq!(plan.event_kind, WorkEventKind::StatusChanged);
        }
        DodOutcome::ManualCloseAllowed => {
            if manual_requested && actor.can_manual_close() {
                let plan = res.unwrap();
                assert_eq!(plan.closure_kind, Some(ClosureKind::Manual));
                assert_eq!(plan.event_kind, WorkEventKind::ManualClose);
            } else {
                assert_eq!(res, Err(WorkRefusal::ZeroChecksManualCloseRequired));
            }
        }
        DodOutcome::ZeroChecksRequiresLeadOrOwner => {
            assert_eq!(res, Err(WorkRefusal::ZeroChecksManualCloseRequired));
        }
        DodOutcome::AllRequiredChildrenCanceled => {
            assert_eq!(res, Err(WorkRefusal::AllRequiredChildrenCanceled));
        }
        DodOutcome::Unmet { .. } => {
            assert!(matches!(res, Err(WorkRefusal::UnmetChecks { .. })));
        }
    }
}

#[test]
fn exhaustive_transition_matrix_all_outcomes_and_actors() {
    let actors = [
        WorkActor::human_owner("owner-1"),
        WorkActor::agent("lead-1", true),
        WorkActor::agent("worker-1", false),
        WorkActor::plugin("github"),
        WorkActor::system(),
    ];
    let outcomes = [
        DodOutcome::SatisfiedVerified,
        DodOutcome::ManualCloseAllowed,
        DodOutcome::AllRequiredChildrenCanceled,
        DodOutcome::Unmet {
            pending_check_ids: vec![1],
            failed_check_ids: vec![2],
            open_child_ids: vec![3],
        },
        DodOutcome::ZeroChecksRequiresLeadOrOwner,
    ];

    for from in WorkStatus::ALL {
        for to in WorkStatus::ALL {
            assert!(!(from == to && is_structurally_valid_transition(from, to)));
            for is_shipped in [false, true] {
                for dod in &outcomes {
                    for actor in &actors {
                        for manual_requested in [false, true] {
                            assert_transition_outcome(
                                from,
                                to,
                                is_shipped,
                                dod,
                                actor,
                                manual_requested,
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn pre_ship_revert_and_first_done_at_immutability() {
    let lead = WorkActor::agent("lead-1", true);
    let worker = WorkActor::agent("worker-1", false);
    let plugin = WorkActor::plugin("github");

    let plan =
        plan_pre_ship_revert(WorkStatus::Done, false, &lead, Some("  reverted PR  ")).unwrap();
    assert_eq!(plan.from, WorkStatus::Done);
    assert_eq!(plan.to, WorkStatus::InReview);
    assert_eq!(plan.event_kind, WorkEventKind::RevertedBeforeShip);
    assert_eq!(plan.reason.as_deref(), Some("reverted PR"));

    assert!(plan_pre_ship_revert(WorkStatus::Done, false, &plugin, None).is_ok());
    assert_eq!(
        plan_pre_ship_revert(WorkStatus::Done, false, &worker, None),
        Err(WorkRefusal::LeadOrOwnerRequired)
    );
    assert_eq!(
        plan_pre_ship_revert(WorkStatus::Done, true, &lead, None),
        Err(WorkRefusal::CannotRevertShippedItem)
    );
    assert_eq!(
        plan_pre_ship_revert(WorkStatus::Working, false, &lead, None),
        Err(WorkRefusal::InvalidTransition {
            from: WorkStatus::Working,
            to: WorkStatus::InReview,
        })
    );

    assert_eq!(resolve_first_done_at(None, WorkStatus::Working, 100), None);
    assert_eq!(
        resolve_first_done_at(None, WorkStatus::Done, 500),
        Some(500)
    );
    assert_eq!(
        resolve_first_done_at(Some(500), WorkStatus::InReview, 700),
        Some(500)
    );
    assert_eq!(
        resolve_first_done_at(Some(500), WorkStatus::Done, 900),
        Some(500)
    );
}

#[test]
fn trust_level_guards_prevent_self_attestation_and_cross_kind_proof() {
    for kind in CheckKind::ALL {
        assert_eq!(
            validate_evidence_trust_for_check(EvidenceTrustLevel::UnverifiedClaim, kind),
            Err(WorkRefusal::InsufficientEvidenceTrust(
                EvidenceTrustLevel::UnverifiedClaim,
                kind,
            ))
        );
    }

    assert!(
        validate_evidence_trust_for_check(
            EvidenceTrustLevel::VerifiedExternal,
            CheckKind::PrMerged
        )
        .is_ok()
    );
    assert!(
        validate_evidence_trust_for_check(EvidenceTrustLevel::VerifiedHuman, CheckKind::PrMerged)
            .is_err()
    );
    assert!(
        validate_evidence_trust_for_check(EvidenceTrustLevel::KernelObserved, CheckKind::CiGreen)
            .is_err()
    );
    assert!(
        validate_evidence_trust_for_check(
            EvidenceTrustLevel::VerifiedExternal,
            CheckKind::OwnerAccepted
        )
        .is_err()
    );
    assert!(
        validate_evidence_trust_for_check(
            EvidenceTrustLevel::KernelObserved,
            CheckKind::OwnerAccepted
        )
        .is_err()
    );
    assert!(
        validate_evidence_trust_for_check(
            EvidenceTrustLevel::VerifiedHuman,
            CheckKind::OwnerAccepted
        )
        .is_ok()
    );
    assert!(
        validate_evidence_trust_for_check(
            EvidenceTrustLevel::KernelObserved,
            CheckKind::ArtifactAttached
        )
        .is_ok()
    );
}

#[test]
fn evidence_matching_ci_counts_and_sha_advance_reset() {
    let artifact_ev = evidence(
        1,
        EvidenceKind::Artifact,
        EvidenceState::Passed,
        EvidenceTrustLevel::KernelObserved,
        10,
        EvidenceDetail::None,
    );
    let artifact_check = check(1, CheckKind::ArtifactAttached, true, CheckStatus::Pending);
    let owner_check = check(2, CheckKind::OwnerAccepted, true, CheckStatus::Pending);
    let ci_check = check(3, CheckKind::CiGreen, true, CheckStatus::Pending);
    let pr_check = check(4, CheckKind::PrMerged, true, CheckStatus::Pending);

    assert!(can_evidence_satisfy_check(&artifact_check, &artifact_ev));
    assert!(!can_evidence_satisfy_check(&owner_check, &artifact_ev));
    assert!(!can_evidence_satisfy_check(&ci_check, &artifact_ev));
    assert!(!can_evidence_satisfy_check(&pr_check, &artifact_ev));

    let mut bound_pr_check = check(5, CheckKind::PrMerged, true, CheckStatus::Pending);
    bound_pr_check.target_ref = Some("github:example/repo#42".to_owned());
    let mut wrong_pr_ev = evidence(
        2,
        EvidenceKind::Pr,
        EvidenceState::Merged,
        EvidenceTrustLevel::VerifiedExternal,
        20,
        EvidenceDetail::None,
    );
    wrong_pr_ev.external_id = Some("github:example/repo#99".to_owned());
    assert!(!can_evidence_satisfy_check(&bound_pr_check, &wrong_pr_ev));

    let mut matching_pr_ev = wrong_pr_ev.clone();
    matching_pr_ev.external_id = Some("github:example/repo#42".to_owned());
    assert!(can_evidence_satisfy_check(&bound_pr_check, &matching_pr_ev));

    let mut reverted_pr_ev = matching_pr_ev;
    reverted_pr_ev.state = EvidenceState::Reverted;
    assert!(does_evidence_fail_check(&bound_pr_check, &reverted_pr_ev));
    assert!(!can_evidence_satisfy_check(
        &bound_pr_check,
        &reverted_pr_ev
    ));

    let partial_ci_ev = evidence(
        3,
        EvidenceKind::CiSuite,
        EvidenceState::Passed,
        EvidenceTrustLevel::VerifiedExternal,
        30,
        EvidenceDetail::CiSuite(CiSuiteEvidenceInfo {
            head_sha: "abc123".to_owned(),
            passed_count: 5,
            failed_count: 1,
            pending_count: 1,
            total_count: 7,
        }),
    );
    assert!(!can_evidence_satisfy_check(&ci_check, &partial_ci_ev));
    assert!(does_evidence_fail_check(&ci_check, &partial_ci_ev));

    let green_ci_ev = evidence(
        4,
        EvidenceKind::CiSuite,
        EvidenceState::Passed,
        EvidenceTrustLevel::VerifiedExternal,
        40,
        EvidenceDetail::CiSuite(CiSuiteEvidenceInfo {
            head_sha: "abc123".to_owned(),
            passed_count: 7,
            failed_count: 0,
            pending_count: 0,
            total_count: 7,
        }),
    );
    assert!(can_evidence_satisfy_check(&ci_check, &green_ci_ev));
    assert!(!does_evidence_fail_check(&ci_check, &green_ci_ev));

    assert!(should_reset_ci_check_on_sha_advance(
        Some("abcdef"),
        "123456"
    ));
    assert!(!should_reset_ci_check_on_sha_advance(
        Some("ABCDEF"),
        "abcdef"
    ));
    assert!(!should_reset_ci_check_on_sha_advance(None, "abcdef"));
    assert!(!should_reset_ci_check_on_sha_advance(Some("abcdef"), "  "));
}

#[test]
fn waive_owner_accept_and_direct_pass_guards() {
    let owner = WorkActor::human_owner("owner-1");
    let non_owner_human = WorkActor {
        kind: ActorKind::Human,
        id: Some("guest-1".to_owned()),
        is_human_owner: false,
        is_lead: true,
    };
    let lead_agent = WorkActor::agent("lead-1", true);

    assert_eq!(
        validate_check_waive(&lead_agent, Some("shipped hotfix")),
        Err(WorkRefusal::OwnerRequired)
    );
    assert_eq!(
        validate_check_waive(&non_owner_human, Some("shipped hotfix")),
        Err(WorkRefusal::OwnerRequired)
    );
    assert_eq!(
        validate_check_waive(&owner, Some("   ")),
        Err(WorkRefusal::WaiveReasonRequired)
    );
    assert_eq!(
        validate_check_waive(&owner, None),
        Err(WorkRefusal::WaiveReasonRequired)
    );
    assert_eq!(
        validate_check_waive(&owner, Some("  Covered by manual test  ")),
        Ok("Covered by manual test".to_owned())
    );

    assert!(validate_owner_accept(&owner).is_ok());
    assert_eq!(
        validate_owner_accept(&lead_agent),
        Err(WorkRefusal::OwnerRequired)
    );
    assert_eq!(
        validate_owner_accept(&non_owner_human),
        Err(WorkRefusal::OwnerRequired)
    );

    let owner_check = check(1, CheckKind::OwnerAccepted, true, CheckStatus::Pending);
    assert_eq!(
        validate_direct_check_pass(&owner, &owner_check, None),
        Ok(EvidenceTrustLevel::VerifiedHuman)
    );
    assert_eq!(
        validate_direct_check_pass(&lead_agent, &owner_check, None),
        Err(WorkRefusal::OwnerRequired)
    );

    let pr_check = check(2, CheckKind::PrMerged, true, CheckStatus::Pending);
    assert_eq!(
        validate_direct_check_pass(&lead_agent, &pr_check, None),
        Err(WorkRefusal::InsufficientEvidenceTrust(
            EvidenceTrustLevel::UnverifiedClaim,
            CheckKind::PrMerged,
        ))
    );
    let unverified_pr = evidence(
        9,
        EvidenceKind::Pr,
        EvidenceState::Merged,
        EvidenceTrustLevel::UnverifiedClaim,
        50,
        EvidenceDetail::None,
    );
    assert_eq!(
        validate_direct_check_pass(&owner, &pr_check, Some(&unverified_pr)),
        Err(WorkRefusal::InsufficientEvidenceTrust(
            EvidenceTrustLevel::UnverifiedClaim,
            CheckKind::PrMerged,
        ))
    );
}

#[test]
fn dod_evaluator_and_done_request_demotion_rules() {
    let lead = WorkActor::agent("lead-1", true);
    let worker = WorkActor::agent("worker-1", false);
    let owner = WorkActor::human_owner("owner-1");

    // 0 checks + 0 children: cannot auto-close without authorized manual close.
    assert_eq!(
        evaluate_dod(&[], &[], &worker, true),
        DodOutcome::ZeroChecksRequiresLeadOrOwner
    );
    assert_eq!(
        evaluate_dod(&[], &[], &lead, false),
        DodOutcome::ZeroChecksRequiresLeadOrOwner
    );
    assert_eq!(
        evaluate_dod(&[], &[], &lead, true),
        DodOutcome::ManualCloseAllowed
    );
    assert_eq!(
        resolve_done_request(WorkStatus::Working, &[], &[], &lead, true, Some("  ")),
        Err(WorkRefusal::ManualCloseReasonRequired)
    );
    assert_eq!(
        resolve_done_request(
            WorkStatus::Working,
            &[],
            &[],
            &lead,
            true,
            Some("Non-code decision complete")
        ),
        Ok(DoneResolution::Closed {
            to: WorkStatus::Done,
            closure_kind: ClosureKind::Manual,
            event_kind: WorkEventKind::ManualClose,
        })
    );
    assert_eq!(
        resolve_done_request(WorkStatus::Working, &[], &[], &owner, true, None),
        Ok(DoneResolution::Closed {
            to: WorkStatus::Done,
            closure_kind: ClosureKind::Manual,
            event_kind: WorkEventKind::ManualClose,
        })
    );

    // Optional checks & optional children do not block or count as required gates.
    let optional_checks = [check(1, CheckKind::CiGreen, false, CheckStatus::Failed)];
    let optional_children = [child(10, "OS-10", WorkStatus::Working, false, vec![])];
    assert_eq!(
        evaluate_dod(&optional_checks, &optional_children, &lead, true),
        DodOutcome::ManualCloseAllowed
    );

    // Untrusted Passed and invalid Waived rows are treated as unmet and demote to InReview.
    let spoofed_checks = [
        passed_check(1, CheckKind::PrMerged, EvidenceTrustLevel::UnverifiedClaim),
        waived_check(2, CheckKind::CiGreen, ActorKind::Agent, "agent waived"),
        waived_check(3, CheckKind::Custom, ActorKind::Human, "   "),
    ];
    assert_eq!(
        evaluate_dod(&spoofed_checks, &[], &lead, true),
        DodOutcome::Unmet {
            pending_check_ids: vec![1, 2, 3],
            failed_check_ids: vec![],
            open_child_ids: vec![],
        }
    );
    assert_eq!(
        resolve_done_request(
            WorkStatus::Working,
            &spoofed_checks,
            &[],
            &lead,
            false,
            None
        ),
        Ok(DoneResolution::DemotedToInReview {
            to: WorkStatus::InReview,
            already_in_review: false,
            pending_check_ids: vec![1, 2, 3],
            failed_check_ids: vec![],
            open_child_ids: vec![],
        })
    );

    // Calling task_done from InReview reports already_in_review = true.
    let failed_ci = [check(7, CheckKind::CiGreen, true, CheckStatus::Failed)];
    assert_eq!(
        resolve_done_request(WorkStatus::InReview, &failed_ci, &[], &lead, false, None),
        Ok(DoneResolution::DemotedToInReview {
            to: WorkStatus::InReview,
            already_in_review: true,
            pending_check_ids: vec![],
            failed_check_ids: vec![7],
            open_child_ids: vec![],
        })
    );
}

#[test]
fn dod_all_canceled_children_verified_close_and_progress_nudge() {
    let lead = WorkActor::agent("lead-1", true);
    let worker = WorkActor::agent("worker-1", false);
    let owner = WorkActor::human_owner("owner-1");

    // All required children canceled without any passed parent check -> AllRequiredChildrenCanceled.
    let canceled_children = [
        child(1, "OS-1", WorkStatus::Canceled, true, vec![]),
        child(2, "OS-2", WorkStatus::Canceled, true, vec![]),
    ];
    let waived_owner = [waived_check(
        10,
        CheckKind::OwnerAccepted,
        ActorKind::Human,
        "waived",
    )];
    assert_eq!(
        evaluate_dod(&waived_owner, &canceled_children, &lead, true),
        DodOutcome::AllRequiredChildrenCanceled
    );
    assert_eq!(
        resolve_done_request(
            WorkStatus::Working,
            &waived_owner,
            &canceled_children,
            &owner,
            true,
            None
        ),
        Err(WorkRefusal::AllRequiredChildrenCanceled)
    );

    // If a parent check validly passed, all-canceled children do not block completion.
    let passed_artifact = [passed_check(
        11,
        CheckKind::ArtifactAttached,
        EvidenceTrustLevel::KernelObserved,
    )];
    assert_eq!(
        evaluate_dod(&passed_artifact, &canceled_children, &lead, false),
        DodOutcome::SatisfiedVerified
    );

    // All checks validly satisfied -> SatisfiedVerified.
    let satisfied = [
        passed_check(
            20,
            CheckKind::PrMerged,
            EvidenceTrustLevel::VerifiedExternal,
        ),
        passed_check(21, CheckKind::CiGreen, EvidenceTrustLevel::VerifiedExternal),
        passed_check(
            22,
            CheckKind::OwnerAccepted,
            EvidenceTrustLevel::VerifiedHuman,
        ),
    ];
    assert_eq!(
        resolve_done_request(WorkStatus::InReview, &satisfied, &[], &worker, false, None),
        Ok(DoneResolution::Closed {
            to: WorkStatus::Done,
            closure_kind: ClosureKind::Verified,
            event_kind: WorkEventKind::StatusChanged,
        })
    );

    // Refuses close requests from non-closable stages.
    for blocked_stage in [WorkStatus::Backlog, WorkStatus::Done, WorkStatus::Canceled] {
        assert_eq!(
            resolve_done_request(blocked_stage, &satisfied, &[], &owner, false, None),
            Err(WorkRefusal::InvalidTransition {
                from: blocked_stage,
                to: WorkStatus::Done,
            })
        );
    }

    // Progress helper nudges Todo -> Working only and never returns Done.
    assert_eq!(
        nudge_stage_for_progress(WorkStatus::Todo, 1, 5),
        Some(WorkStatus::Working)
    );
    assert_eq!(
        nudge_stage_for_progress(WorkStatus::Todo, 5, 5),
        Some(WorkStatus::Working)
    );
    assert_eq!(nudge_stage_for_progress(WorkStatus::Working, 5, 5), None);
    assert_eq!(nudge_stage_for_progress(WorkStatus::InReview, 5, 5), None);
    assert_eq!(nudge_stage_for_progress(WorkStatus::Todo, 0, 5), None);
    assert_eq!(nudge_stage_for_progress(WorkStatus::Todo, 3, 0), None);
}

#[test]
fn assignment_bijection_single_lead_and_uniqueness() {
    let lead_human = WorkAssignment {
        thread_id: 1,
        principal_kind: PrincipalKind::Human,
        agent_id: None,
        role: AssignmentRole::Lead,
        display_name: None,
    };
    let helper_agent = WorkAssignment {
        thread_id: 1,
        principal_kind: PrincipalKind::Agent,
        agent_id: Some("reviewer-1".to_owned()),
        role: AssignmentRole::Reviewer,
        display_name: None,
    };
    let second_helper = WorkAssignment {
        thread_id: 1,
        principal_kind: PrincipalKind::Agent,
        agent_id: Some("contrib-1".to_owned()),
        role: AssignmentRole::Contributor,
        display_name: None,
    };
    assert!(
        validate_assignments(&[lead_human.clone(), helper_agent.clone(), second_helper]).is_ok()
    );

    let bad_human = WorkAssignment {
        agent_id: Some("should-not-exist".to_owned()),
        ..lead_human.clone()
    };
    assert!(validate_assignment(&bad_human).is_err());

    let bad_agent = WorkAssignment {
        agent_id: Some("  ".to_owned()),
        ..helper_agent.clone()
    };
    assert!(validate_assignment(&bad_agent).is_err());

    let second_lead = WorkAssignment {
        thread_id: 1,
        principal_kind: PrincipalKind::Agent,
        agent_id: Some("lead-2".to_owned()),
        role: AssignmentRole::Lead,
        display_name: None,
    };
    assert!(validate_assignments(&[lead_human, second_lead]).is_err());

    assert!(validate_assignments(&[helper_agent.clone(), helper_agent]).is_err());
}

#[test]
fn symmetric_cycle_detection_handles_mixed_blocks_and_depends_on() {
    for kind in RelationKind::ALL {
        assert_eq!(
            validate_relation_acyclic(&[], 10, 10, kind),
            Err(WorkRefusal::SelfRelation { thread_id: 10 })
        );
    }

    let edges = [RelationEdge {
        from_thread_id: 1,
        to_thread_id: 2,
        kind: RelationKind::DependsOn,
    }];
    // 1 depends_on 2 == 2 blocks 1, so 1 blocks 2 creates a 2-cycle.
    assert_eq!(
        validate_relation_acyclic(&edges, 1, 2, RelationKind::Blocks),
        Err(WorkRefusal::RelationCycle {
            from: 1,
            to: 2,
            kind: RelationKind::Blocks,
        })
    );
    assert!(validate_relation_acyclic(&edges, 2, 1, RelationKind::Blocks).is_ok());

    // 3-node mixed cycle: 1 depends_on 2, 3 blocks 2 (i.e. 2 depends_on 3) => 3 depends_on 1 cycles.
    let mixed = [
        RelationEdge {
            from_thread_id: 1,
            to_thread_id: 2,
            kind: RelationKind::DependsOn,
        },
        RelationEdge {
            from_thread_id: 3,
            to_thread_id: 2,
            kind: RelationKind::Blocks,
        },
    ];
    assert_eq!(
        validate_relation_acyclic(&mixed, 3, 1, RelationKind::DependsOn),
        Err(WorkRefusal::RelationCycle {
            from: 3,
            to: 1,
            kind: RelationKind::DependsOn,
        })
    );
    assert_eq!(
        validate_relation_acyclic(&mixed, 1, 3, RelationKind::Blocks),
        Err(WorkRefusal::RelationCycle {
            from: 1,
            to: 3,
            kind: RelationKind::Blocks,
        })
    );

    // Diamond DAG is allowed: 4 -> 2, 4 -> 3, 2 -> 1, 3 -> 1.
    let diamond = [
        RelationEdge {
            from_thread_id: 4,
            to_thread_id: 2,
            kind: RelationKind::DependsOn,
        },
        RelationEdge {
            from_thread_id: 4,
            to_thread_id: 3,
            kind: RelationKind::DependsOn,
        },
        RelationEdge {
            from_thread_id: 2,
            to_thread_id: 1,
            kind: RelationKind::DependsOn,
        },
    ];
    assert!(validate_relation_acyclic(&diamond, 3, 1, RelationKind::DependsOn).is_ok());

    // Non-ordering relation kinds allow mutual links.
    let mutual_rel = [RelationEdge {
        from_thread_id: 1,
        to_thread_id: 2,
        kind: RelationKind::RelatesTo,
    }];
    assert!(validate_relation_acyclic(&mutual_rel, 2, 1, RelationKind::RelatesTo).is_ok());
    assert!(validate_relation_acyclic(&mutual_rel, 2, 1, RelationKind::RegressionOf).is_ok());
    assert!(validate_relation_acyclic(&mutual_rel, 2, 1, RelationKind::Duplicates).is_ok());
}

#[test]
fn finish_line_sort_tie_breaking_relations_and_cyclic_resilience() {
    let items = [
        child(6, "OS-6", WorkStatus::Canceled, true, vec![]),
        child(5, "OS-5", WorkStatus::Backlog, true, vec![]),
        child(4, "OS-4", WorkStatus::Todo, true, vec![999]),
        child(3, "OS-3", WorkStatus::Working, true, vec![3]),
        child(2, "OS-2", WorkStatus::InReview, true, vec![]),
        child(1, "OS-1", WorkStatus::Done, true, vec![]),
    ];
    let sorted = sort_finish_line_children(&items);
    let ids: Vec<i64> = sorted.iter().map(|c| c.thread_id).collect();
    assert_eq!(ids, vec![1, 2, 3, 4, 5, 6]);

    let rels = [
        RelationEdge {
            from_thread_id: 1,
            to_thread_id: 4,
            kind: RelationKind::DependsOn,
        },
        RelationEdge {
            from_thread_id: 5,
            to_thread_id: 2,
            kind: RelationKind::Blocks,
        },
    ];
    let rel_sorted = sort_finish_line_children_with_relations(&items, &rels);
    let pos: BTreeMap<i64, usize> = rel_sorted
        .iter()
        .enumerate()
        .map(|(i, c)| (c.thread_id, i))
        .collect();
    assert!(pos[&4] < pos[&1]);
    assert!(pos[&5] < pos[&2]);

    // Corrupted cyclic input never panics and drops no children.
    let cyclic = [
        child(1, "OS-1", WorkStatus::Todo, true, vec![2]),
        child(2, "OS-2", WorkStatus::Done, true, vec![1]),
        child(3, "OS-3", WorkStatus::Working, true, vec![]),
    ];
    let cyclic_sorted = sort_finish_line_children(&cyclic);
    assert_eq!(cyclic_sorted.len(), 3);
    assert_eq!(cyclic_sorted[0].thread_id, 3);
    assert_eq!(cyclic_sorted[1].thread_id, 2);
    assert_eq!(cyclic_sorted[2].thread_id, 1);
}

#[test]
fn property_random_graphs_symmetry_topological_and_permutation_invariance() {
    let mut seed: u64 = 0x5EED_CAFE_1234_5678;
    let stages = WorkStatus::ALL;

    for _ in 0..200 {
        let n = usize::try_from((lcg_next(&mut seed) % 8) + 2).unwrap();
        let mut edges: Vec<RelationEdge> = Vec::new();
        let mut dep_pairs: Vec<(i64, i64)> = Vec::new();

        for i in 0..n {
            for j in (i + 1)..n {
                if lcg_next(&mut seed).is_multiple_of(3) {
                    let a = i64::try_from(i + 1).unwrap();
                    let b = i64::try_from(j + 1).unwrap();
                    // Orientation: higher id depends on lower id (guaranteed DAG).
                    let (dep, prereq) = (b, a);
                    dep_pairs.push((dep, prereq));
                    if lcg_next(&mut seed).is_multiple_of(2) {
                        edges.push(RelationEdge {
                            from_thread_id: dep,
                            to_thread_id: prereq,
                            kind: RelationKind::DependsOn,
                        });
                    } else {
                        edges.push(RelationEdge {
                            from_thread_id: prereq,
                            to_thread_id: dep,
                            kind: RelationKind::Blocks,
                        });
                    }
                }
            }
        }

        // Acyclicity symmetry across candidate edges.
        let n_u64 = u64::try_from(n).unwrap();
        let cand_a = i64::try_from((lcg_next(&mut seed) % n_u64) + 1).unwrap();
        let cand_b = i64::try_from((lcg_next(&mut seed) % n_u64) + 1).unwrap();
        if cand_a != cand_b {
            let as_depends =
                validate_relation_acyclic(&edges, cand_a, cand_b, RelationKind::DependsOn);
            let as_blocks = validate_relation_acyclic(&edges, cand_b, cand_a, RelationKind::Blocks);
            assert_eq!(as_depends.is_ok(), as_blocks.is_ok());
        }

        let stages_len = u64::try_from(stages.len()).unwrap();
        let mut children: Vec<ChildWorkItem> = (1..=n)
            .map(|idx| {
                let id = i64::try_from(idx).unwrap();
                let stage_idx = usize::try_from(lcg_next(&mut seed) % stages_len).unwrap();
                let stage = stages[stage_idx];
                let deps = dep_pairs
                    .iter()
                    .filter(|(dep, _)| *dep == id)
                    .map(|(_, prereq)| *prereq)
                    .collect();
                child(id, &format!("OS-{id}"), stage, true, deps)
            })
            .collect();

        let first_order: Vec<i64> = sort_finish_line_children(&children)
            .into_iter()
            .map(|c| c.thread_id)
            .collect();
        let pos: BTreeMap<i64, usize> = first_order
            .iter()
            .enumerate()
            .map(|(i, &id)| (id, i))
            .collect();
        for &(dep, prereq) in &dep_pairs {
            assert!(pos[&prereq] < pos[&dep]);
        }

        // Reverse and shuffle input to verify permutation invariance.
        children.reverse();
        for i in (1..children.len()).rev() {
            let bound = u64::try_from(i + 1).unwrap();
            let j = usize::try_from(lcg_next(&mut seed) % bound).unwrap();
            children.swap(i, j);
        }
        let shuffled_order: Vec<i64> = sort_finish_line_children(&children)
            .into_iter()
            .map(|c| c.thread_id)
            .collect();
        assert_eq!(first_order, shuffled_order);
    }
}

#[test]
fn derived_flags_and_status_line_rules() {
    // All required children canceled sets needs_decision and keeps item visible.
    let canceled = [
        child(1, "OS-1", WorkStatus::Canceled, true, vec![]),
        child(2, "OS-2", WorkStatus::Canceled, true, vec![]),
    ];
    let mut input = base_flags_input(WorkStatus::Working, &[], &canceled, &[], &[]);
    let flags_agent_lead = derive_flags(&input);
    assert!(flags_agent_lead.needs_decision);
    assert_eq!(
        flags_agent_lead.needs_decision_reason.as_deref(),
        Some(NEEDS_DECISION_ALL_REQUIRED_CHILDREN_CANCELED)
    );
    assert!(!flags_agent_lead.needs_you);

    input.lead_is_human_or_unavailable = true;
    let flags_human_lead = derive_flags(&input);
    assert!(flags_human_lead.needs_you);

    let proof_canceled = summarize_proof(&[], &canceled, &[]);
    assert_eq!(
        compose_status_line(&StatusLineInput {
            stage: WorkStatus::Working,
            closure_kind: None,
            flags: &flags_agent_lead,
            proof: &proof_canceled,
            checks: &[],
            children: &canceled,
            evidence: &[],
        }),
        "Needs decision: all required items canceled"
    );

    // Cleared when issue transitions to Canceled.
    let terminal_flags = derive_flags(&base_flags_input(
        WorkStatus::Canceled,
        &[],
        &canceled,
        &[],
        &[],
    ));
    assert!(!terminal_flags.needs_decision);
    assert!(!terminal_flags.needs_you);
    assert!(!terminal_flags.blocked);

    // Starts after <key> from both outgoing DependsOn and incoming Blocks; earliest wins.
    let rels = [
        relation_target(
            RelationKind::DependsOn,
            RelationDirection::Outgoing,
            40,
            "OS-431",
            WorkStatus::Working,
            2_000,
        ),
        relation_target(
            RelationKind::Blocks,
            RelationDirection::Incoming,
            41,
            "OS-426",
            WorkStatus::InReview,
            1_000,
        ),
        relation_target(
            RelationKind::DependsOn,
            RelationDirection::Outgoing,
            42,
            "OS-420",
            WorkStatus::Done,
            500,
        ),
    ];
    let blocked_flags = derive_flags(&base_flags_input(WorkStatus::Todo, &[], &[], &[], &rels));
    assert!(blocked_flags.blocked);
    assert_eq!(
        blocked_flags.blocked_reason.as_deref(),
        Some("Starts after OS-426")
    );
    assert_eq!(blocked_flags.blocked_since_ms, Some(1_000));
}

#[test]
fn derived_flags_build_tracking_and_regression_rules() {
    // Done + build_tracking_enabled gating + unverified build ignored + regression found.
    let fake_build = [evidence(
        1,
        EvidenceKind::InBuild,
        EvidenceState::Passed,
        EvidenceTrustLevel::UnverifiedClaim,
        100,
        EvidenceDetail::Build(BuildEvidenceInfo {
            platform: "ios".to_owned(),
            build_number: "999".to_owned(),
            version: None,
            commit_sha: "deadbeef".to_owned(),
            release_tag: None,
        }),
    )];
    let reg_rel = [relation_target(
        RelationKind::RegressionOf,
        RelationDirection::Incoming,
        90,
        "OS-500",
        WorkStatus::Todo,
        2_000,
    )];
    let mut untracked_done_in = base_flags_input(WorkStatus::Done, &[], &[], &fake_build, &reg_rel);
    untracked_done_in.build_tracking_enabled = false;
    let untracked_done = derive_flags(&untracked_done_in);
    assert!(!untracked_done.is_shipped);
    assert_eq!(untracked_done.build_label, None);
    assert_eq!(untracked_done.shipped_label, None);
    assert!(untracked_done.regression_found);

    let mut tracked_done_in = base_flags_input(WorkStatus::Done, &[], &[], &fake_build, &reg_rel);
    tracked_done_in.build_tracking_enabled = true;
    let tracked_done = derive_flags(&tracked_done_in);
    assert!(!tracked_done.is_shipped);
    assert_eq!(
        tracked_done.build_label.as_deref(),
        Some("Not in a build yet")
    );
    assert_eq!(
        compose_status_line(&StatusLineInput {
            stage: WorkStatus::Done,
            closure_kind: Some(ClosureKind::Manual),
            flags: &tracked_done,
            proof: &ProofSummary::default(),
            checks: &[],
            children: &[],
            evidence: &fake_build,
        }),
        "Closed manually · Not in a build yet · Regression found"
    );

    let verified_build = [evidence(
        2,
        EvidenceKind::InBuild,
        EvidenceState::Passed,
        EvidenceTrustLevel::VerifiedExternal,
        200,
        EvidenceDetail::Build(BuildEvidenceInfo {
            platform: "ios".to_owned(),
            build_number: "412".to_owned(),
            version: Some("1.2".to_owned()),
            commit_sha: "abc123".to_owned(),
            release_tag: None,
        }),
    )];
    let mut shipped_in = base_flags_input(WorkStatus::Done, &[], &[], &verified_build, &[]);
    shipped_in.build_tracking_enabled = true;
    let shipped_flags = derive_flags(&shipped_in);
    assert!(shipped_flags.is_shipped);
    assert_eq!(shipped_flags.shipped_label.as_deref(), Some("In build 412"));
    assert_eq!(shipped_flags.build_label.as_deref(), Some("In build 412"));
}

#[test]
fn ordinal_formatting_handles_teens_and_high_numbers() {
    assert_eq!(format_ordinal(1), "1st");
    assert_eq!(format_ordinal(2), "2nd");
    assert_eq!(format_ordinal(3), "3rd");
    assert_eq!(format_ordinal(4), "4th");
    assert_eq!(format_ordinal(11), "11th");
    assert_eq!(format_ordinal(12), "12th");
    assert_eq!(format_ordinal(13), "13th");
    assert_eq!(format_ordinal(21), "21st");
    assert_eq!(format_ordinal(22), "22nd");
    assert_eq!(format_ordinal(23), "23rd");
    assert_eq!(format_ordinal(111), "111th");
}

#[test]
fn status_line_merge_queue_honesty_and_fallbacks() {
    let empty_flags = derive_flags(&base_flags_input(WorkStatus::InReview, &[], &[], &[], &[]));

    // Queue position shown ONLY when Some(pos).
    let queued_with_pos = [
        evidence(
            1,
            EvidenceKind::Pr,
            EvidenceState::Pending,
            EvidenceTrustLevel::VerifiedExternal,
            100,
            EvidenceDetail::Pr(PrEvidenceInfo {
                repo: "example/repo".to_owned(),
                number: 212,
                head_sha: None,
                merge_commit_sha: None,
                merge_state: MergeState::InMergeQueue,
                merge_queue_position: Some(2),
            }),
        ),
        evidence(
            2,
            EvidenceKind::CiSuite,
            EvidenceState::Passed,
            EvidenceTrustLevel::VerifiedExternal,
            101,
            EvidenceDetail::CiSuite(CiSuiteEvidenceInfo {
                head_sha: "abc".to_owned(),
                passed_count: 5,
                failed_count: 0,
                pending_count: 0,
                total_count: 5,
            }),
        ),
    ];
    assert_eq!(
        compose_status_line(&StatusLineInput {
            stage: WorkStatus::InReview,
            closure_kind: None,
            flags: &empty_flags,
            proof: &ProofSummary::default(),
            checks: &[],
            children: &[],
            evidence: &queued_with_pos,
        }),
        "PR #212, 2nd in merge queue · Checks pass, 5 of 5"
    );

    let queued_no_pos = [evidence(
        1,
        EvidenceKind::Pr,
        EvidenceState::Pending,
        EvidenceTrustLevel::VerifiedExternal,
        100,
        EvidenceDetail::Pr(PrEvidenceInfo {
            repo: "example/repo".to_owned(),
            number: 212,
            head_sha: None,
            merge_commit_sha: None,
            merge_state: MergeState::InMergeQueue,
            merge_queue_position: None,
        }),
    )];
    assert_eq!(
        compose_status_line(&StatusLineInput {
            stage: WorkStatus::InReview,
            closure_kind: None,
            flags: &empty_flags,
            proof: &ProofSummary::default(),
            checks: &[],
            children: &[],
            evidence: &queued_no_pos,
        }),
        "PR #212, in merge queue"
    );
}

#[test]
fn status_line_pr_state_fallbacks() {
    let empty_flags = derive_flags(&base_flags_input(WorkStatus::InReview, &[], &[], &[], &[]));

    for (state, expected) in [
        (MergeState::AutoMergeEnabled, "PR #212, auto-merge enabled"),
        (MergeState::Approved, "PR #212, ready to merge"),
        (MergeState::ChecksRunning, "PR #212, checks running"),
        (MergeState::ChecksFailed, "PR #212, checks failed"),
        (MergeState::Open, "PR #212, waiting for review"),
        (MergeState::Draft, "PR #212 (draft)"),
    ] {
        let ev = [evidence(
            1,
            EvidenceKind::Pr,
            EvidenceState::Open,
            EvidenceTrustLevel::VerifiedExternal,
            100,
            EvidenceDetail::Pr(PrEvidenceInfo {
                repo: "example/repo".to_owned(),
                number: 212,
                head_sha: None,
                merge_commit_sha: None,
                merge_state: state,
                merge_queue_position: None,
            }),
        )];
        assert_eq!(
            compose_status_line(&StatusLineInput {
                stage: WorkStatus::InReview,
                closure_kind: None,
                flags: &empty_flags,
                proof: &ProofSummary::default(),
                checks: &[],
                children: &[],
                evidence: &ev,
            }),
            expected
        );
    }
}

#[test]
fn status_line_filters_unverified_claims_and_formats_verified_outcomes() {
    let empty_flags = derive_flags(&base_flags_input(WorkStatus::InReview, &[], &[], &[], &[]));

    // Unverified PR/CI claims are never surfaced in status_line.
    let unverified = [
        evidence(
            1,
            EvidenceKind::Pr,
            EvidenceState::Merged,
            EvidenceTrustLevel::UnverifiedClaim,
            100,
            EvidenceDetail::Pr(PrEvidenceInfo {
                repo: "example/repo".to_owned(),
                number: 999,
                head_sha: None,
                merge_commit_sha: None,
                merge_state: MergeState::Merged,
                merge_queue_position: None,
            }),
        ),
        evidence(
            2,
            EvidenceKind::CiSuite,
            EvidenceState::Passed,
            EvidenceTrustLevel::UnverifiedClaim,
            101,
            EvidenceDetail::CiSuite(CiSuiteEvidenceInfo {
                head_sha: "abc".to_owned(),
                passed_count: 7,
                failed_count: 0,
                pending_count: 0,
                total_count: 7,
            }),
        ),
    ];
    assert_eq!(
        compose_status_line(&StatusLineInput {
            stage: WorkStatus::InReview,
            closure_kind: None,
            flags: &empty_flags,
            proof: &ProofSummary::default(),
            checks: &[],
            children: &[],
            evidence: &unverified,
        }),
        "In review"
    );
}

#[test]
fn status_line_formats_failed_ci_and_merged_pr() {
    let empty_flags = derive_flags(&base_flags_input(WorkStatus::InReview, &[], &[], &[], &[]));

    // Verified failed CI counts show exact numbers; verified merged PR on Done shows "PR #N merged".
    let failed_ci = [evidence(
        1,
        EvidenceKind::CiSuite,
        EvidenceState::Failed,
        EvidenceTrustLevel::VerifiedExternal,
        100,
        EvidenceDetail::CiSuite(CiSuiteEvidenceInfo {
            head_sha: "abc".to_owned(),
            passed_count: 5,
            failed_count: 2,
            pending_count: 0,
            total_count: 7,
        }),
    )];
    assert_eq!(
        compose_status_line(&StatusLineInput {
            stage: WorkStatus::InReview,
            closure_kind: None,
            flags: &empty_flags,
            proof: &ProofSummary::default(),
            checks: &[],
            children: &[],
            evidence: &failed_ci,
        }),
        "Checks failed, 2 of 7"
    );

    let merged_pr = [evidence(
        1,
        EvidenceKind::Pr,
        EvidenceState::Merged,
        EvidenceTrustLevel::VerifiedExternal,
        100,
        EvidenceDetail::Pr(PrEvidenceInfo {
            repo: "example/repo".to_owned(),
            number: 212,
            head_sha: None,
            merge_commit_sha: Some("deadbeef".to_owned()),
            merge_state: MergeState::Merged,
            merge_queue_position: None,
        }),
    )];
    let done_flags = derive_flags(&base_flags_input(
        WorkStatus::Done,
        &[],
        &[],
        &merged_pr,
        &[],
    ));
    assert_eq!(
        compose_status_line(&StatusLineInput {
            stage: WorkStatus::Done,
            closure_kind: Some(ClosureKind::Verified),
            flags: &done_flags,
            proof: &ProofSummary::default(),
            checks: &[],
            children: &[],
            evidence: &merged_pr,
        }),
        "PR #212 merged"
    );
}

#[test]
fn target_ref_binding_requires_matching_external_id() {
    let plugin = WorkActor::plugin("github");
    let mut bound_check = check(10, CheckKind::PrMerged, true, CheckStatus::Pending);
    bound_check.target_ref = Some("github:example/repo#42".to_owned());

    let missing_id_ev = evidence(
        10,
        EvidenceKind::Pr,
        EvidenceState::Merged,
        EvidenceTrustLevel::VerifiedExternal,
        100,
        EvidenceDetail::None,
    );
    assert!(!can_evidence_satisfy_check(&bound_check, &missing_id_ev));
    assert!(!does_evidence_fail_check(&bound_check, &missing_id_ev));
    assert_eq!(
        validate_direct_check_pass(&plugin, &bound_check, Some(&missing_id_ev)),
        Err(WorkRefusal::InsufficientEvidenceTrust(
            EvidenceTrustLevel::VerifiedExternal,
            CheckKind::PrMerged,
        ))
    );

    let mut blank_id_ev = missing_id_ev.clone();
    blank_id_ev.external_id = Some("   ".to_owned());
    assert!(!can_evidence_satisfy_check(&bound_check, &blank_id_ev));
    assert!(!does_evidence_fail_check(&bound_check, &blank_id_ev));

    let mut padded_check = bound_check;
    padded_check.target_ref = Some("  github:example/repo#42  ".to_owned());
    let mut padded_ev = missing_id_ev.clone();
    padded_ev.external_id = Some(" github:example/repo#42 ".to_owned());
    assert!(can_evidence_satisfy_check(&padded_check, &padded_ev));

    let unbound_none = check(11, CheckKind::PrMerged, true, CheckStatus::Pending);
    assert!(can_evidence_satisfy_check(&unbound_none, &missing_id_ev));

    let mut unbound_blank = unbound_none;
    unbound_blank.target_ref = Some("   ".to_owned());
    assert!(can_evidence_satisfy_check(&unbound_blank, &missing_id_ev));
}

#[test]
fn empty_ci_suite_zero_of_zero_does_not_satisfy_ci_green() {
    let plugin = WorkActor::plugin("github");
    let ci_check = check(12, CheckKind::CiGreen, true, CheckStatus::Pending);
    let empty_ci_ev = evidence(
        12,
        EvidenceKind::CiSuite,
        EvidenceState::Passed,
        EvidenceTrustLevel::VerifiedExternal,
        120,
        EvidenceDetail::CiSuite(CiSuiteEvidenceInfo {
            head_sha: "abc123".to_owned(),
            passed_count: 0,
            failed_count: 0,
            pending_count: 0,
            total_count: 0,
        }),
    );

    assert!(!can_evidence_satisfy_check(&ci_check, &empty_ci_ev));
    assert!(!does_evidence_fail_check(&ci_check, &empty_ci_ev));
    assert_eq!(
        validate_direct_check_pass(&plugin, &ci_check, Some(&empty_ci_ev)),
        Err(WorkRefusal::InsufficientEvidenceTrust(
            EvidenceTrustLevel::VerifiedExternal,
            CheckKind::CiGreen,
        ))
    );
}

#[test]
fn summarize_proof_children_done_live_consistency_with_evaluate_dod() {
    let owner = WorkActor::human_owner("owner-1");
    let pending_children_check = [check(
        1,
        CheckKind::ChildrenDone,
        true,
        CheckStatus::Pending,
    )];
    let stale_passed_check = [passed_check(
        1,
        CheckKind::ChildrenDone,
        EvidenceTrustLevel::KernelObserved,
    )];

    // Pending row + all required children Done -> live pass matches evaluate_dod.
    let all_done = [
        child(1, "OS-1", WorkStatus::Done, true, vec![]),
        child(2, "OS-2", WorkStatus::Done, true, vec![]),
    ];
    let proof_done = summarize_proof(&pending_children_check, &all_done, &[]);
    assert_eq!(proof_done.required_total, 1);
    assert_eq!(proof_done.required_passed, 1);
    assert_eq!(proof_done.next_missing_proof, None);
    assert_eq!(
        evaluate_dod(&pending_children_check, &all_done, &owner, false),
        DodOutcome::SatisfiedVerified
    );

    // Pending row + Done and Canceled required children -> live pass matches evaluate_dod.
    let done_and_canceled = [
        child(1, "OS-1", WorkStatus::Done, true, vec![]),
        child(2, "OS-2", WorkStatus::Canceled, true, vec![]),
    ];
    let proof_mixed = summarize_proof(&pending_children_check, &done_and_canceled, &[]);
    assert_eq!(proof_mixed.required_passed, 1);
    assert_eq!(proof_mixed.next_missing_proof, None);
    assert_eq!(
        evaluate_dod(&pending_children_check, &done_and_canceled, &owner, false),
        DodOutcome::SatisfiedVerified
    );

    // Stale Passed row + open child -> live pending matches evaluate_dod Unmet.
    let working_and_done = [
        child(1, "OS-1", WorkStatus::Working, true, vec![]),
        child(2, "OS-2", WorkStatus::Done, true, vec![]),
    ];
    let proof_stale = summarize_proof(&stale_passed_check, &working_and_done, &[]);
    assert_eq!(proof_stale.required_passed, 0);
    assert_eq!(
        proof_stale.next_missing_proof.as_deref(),
        Some("1 of 2 items open")
    );
    assert!(matches!(
        evaluate_dod(&stale_passed_check, &working_and_done, &owner, false),
        DodOutcome::Unmet { .. }
    ));

    // Pending and stale Passed rows + all required children Canceled -> matches evaluate_dod.
    let all_canceled = [
        child(1, "OS-1", WorkStatus::Canceled, true, vec![]),
        child(2, "OS-2", WorkStatus::Canceled, true, vec![]),
    ];
    for checks_case in [&pending_children_check[..], &stale_passed_check[..]] {
        let proof_canceled = summarize_proof(checks_case, &all_canceled, &[]);
        assert_eq!(proof_canceled.required_passed, 0);
        assert_eq!(
            proof_canceled.next_missing_proof.as_deref(),
            Some("Decision needed: all required items canceled")
        );
        assert_eq!(
            evaluate_dod(checks_case, &all_canceled, &owner, false),
            DodOutcome::AllRequiredChildrenCanceled
        );
    }

    // Explicit Failed and valid/invalid Waived behavior, plus 0-required-children fallback.
    let failed_check = [check(1, CheckKind::ChildrenDone, true, CheckStatus::Failed)];
    let proof_failed = summarize_proof(&failed_check, &all_done, &[]);
    assert_eq!(proof_failed.required_failed, 1);
    assert_eq!(proof_failed.required_passed, 0);
    assert_eq!(
        proof_failed.next_missing_proof.as_deref(),
        Some("children_done failed")
    );

    let valid_waived = [waived_check(
        1,
        CheckKind::ChildrenDone,
        ActorKind::Human,
        "accepted",
    )];
    let open_child = [child(1, "OS-1", WorkStatus::Working, true, vec![])];
    let proof_waived = summarize_proof(&valid_waived, &open_child, &[]);
    assert_eq!(proof_waived.required_waived, 1);
    assert_eq!(proof_waived.required_passed, 0);

    let invalid_waived = [waived_check(
        1,
        CheckKind::ChildrenDone,
        ActorKind::Agent,
        "self waived",
    )];
    let proof_invalid_waived_done = summarize_proof(&invalid_waived, &all_done, &[]);
    assert_eq!(proof_invalid_waived_done.required_passed, 1);
    assert_eq!(proof_invalid_waived_done.required_waived, 0);
    let proof_invalid_waived_open = summarize_proof(&invalid_waived, &open_child, &[]);
    assert_eq!(proof_invalid_waived_open.required_passed, 0);
    assert_eq!(proof_invalid_waived_open.required_waived, 0);

    let proof_no_children_passed = summarize_proof(&stale_passed_check, &[], &[]);
    assert_eq!(proof_no_children_passed.required_passed, 1);
    let proof_no_children_pending = summarize_proof(&pending_children_check, &[], &[]);
    assert_eq!(proof_no_children_pending.required_passed, 0);
}

#[test]
fn github_repo_and_pr_target_ref_parsing_and_case_insensitive_matching() {
    assert_eq!(
        canonicalize_github_repo("  Acme/Widget-API "),
        Some("acme/widget-api".to_owned())
    );
    assert_eq!(canonicalize_github_repo("acme"), None);
    assert_eq!(canonicalize_github_repo("acme/a/b"), None);
    assert_eq!(canonicalize_github_repo("acme/ bad"), None);
    assert_eq!(
        format_pr_target_ref("Acme/App", 42),
        Some("github:acme/app#42".to_owned())
    );
    assert_eq!(format_pr_target_ref("Acme/App", 0), None);
    assert_eq!(
        parse_pr_target_ref("  github:Acme/App#42  "),
        Some(("acme/app".to_owned(), 42))
    );
    assert_eq!(parse_pr_target_ref("GitHub:acme/app#42"), None);
    assert_eq!(parse_pr_target_ref("github:acme/app#7-legacy"), None);
    assert_eq!(parse_pr_target_ref("github:acme/app#0"), None);
    assert_eq!(parse_pr_target_ref("github:acme/app#"), None);

    let mut bound_check = check(20, CheckKind::PrMerged, true, CheckStatus::Pending);
    bound_check.target_ref = Some("github:Acme/App#42".to_owned());

    let mut same_pr_lower = evidence(
        20,
        EvidenceKind::Pr,
        EvidenceState::Merged,
        EvidenceTrustLevel::VerifiedExternal,
        200,
        EvidenceDetail::None,
    );
    same_pr_lower.external_id = Some("github:acme/app#42".to_owned());
    assert!(can_evidence_satisfy_check(&bound_check, &same_pr_lower));

    for mismatch in [
        "github:acme/app#43",
        "github:acme/app#42-legacy",
        "github:other/app#42",
        "github:acme/other#42",
        "other:acme/app#42",
    ] {
        let mut bad = same_pr_lower.clone();
        bad.external_id = Some(mismatch.to_owned());
        assert!(
            !can_evidence_satisfy_check(&bound_check, &bad),
            "expected mismatch for {mismatch}"
        );
        assert!(!does_evidence_fail_check(&bound_check, &bad));
    }

    let mut non_pr_check = bound_check;
    non_pr_check.target_ref = Some("custom:Alpha".to_owned());
    let mut non_pr_lower = same_pr_lower;
    non_pr_lower.external_id = Some("custom:alpha".to_owned());
    assert!(!can_evidence_satisfy_check(&non_pr_check, &non_pr_lower));
}

#[test]
fn worktree_branch_trailer_and_unique_issue_key_parsers_reject_ambiguity() {
    assert_eq!(parse_worktree_branch_thread_id("os/thread-42"), Some(42));
    assert_eq!(parse_worktree_branch_thread_id(" os/thread-7 "), Some(7));
    assert_eq!(parse_worktree_branch_thread_id("os/thread-0"), None);
    assert_eq!(parse_worktree_branch_thread_id("os/thread-42-extra"), None);
    assert_eq!(
        parse_worktree_branch_thread_id("feature/os/thread-42"),
        None
    );
    assert_eq!(parse_worktree_branch_thread_id("os/thread--1"), None);

    assert_eq!(
        parse_thread_trailer("Summary\nOpenSecond-Thread: thread-99\nThanks"),
        Some(99)
    );
    assert_eq!(
        parse_thread_trailer("opensecond-thread: THREAD-99\nOpenSecond-Thread: thread-99"),
        Some(99)
    );
    assert_eq!(
        parse_thread_trailer("OpenSecond-Thread: thread-1\nOpenSecond-Thread: thread-2"),
        None
    );
    assert_eq!(
        parse_thread_trailer("OpenSecond-Thread: thread-99 extra"),
        None
    );
    assert_eq!(parse_thread_trailer("OpenSecond-Thread: thread-0"), None);

    assert_eq!(extract_unique_issue_key("Fixes OS-42"), Some(42));
    assert_eq!(extract_unique_issue_key("Refs t-42 and OS-42"), Some(42));
    assert_eq!(extract_unique_issue_key("Fixes OS-1 and OS-2"), None);
    assert_eq!(extract_unique_issue_key("NOOS-42 and T-42x"), None);
    assert_eq!(extract_unique_issue_key("No key here"), None);
}

#[test]
fn extract_reverted_commit_shas_enforces_exact_40_hex_boundaries() {
    let sha_a = "0123456789abcdef0123456789ABCDEF01234567";
    let sha_b = "fedcba9876543210fedcba9876543210fedcba98";
    let msg = format!(
        "Revert \"feature\"\n\nThis reverts commit {sha_a}.\nthis reverts commit {sha_b}\n\
         This reverts commit {sha_a}.\n\
         This reverts commit 0123456789abcdef0123456789abcdef0123456\n\
         This reverts commit 0123456789abcdef0123456789abcdef012345678\n\
         fooThis reverts commit {sha_b}"
    );
    assert_eq!(
        extract_reverted_commit_shas(&msg),
        vec![sha_a.to_ascii_lowercase(), sha_b.to_owned()]
    );
    assert_eq!(
        extract_reverted_commit_shas("No revert here"),
        Vec::<String>::new()
    );
}

#[test]
fn aggregate_ci_counts_dedupes_reruns_and_handles_empty() {
    let (empty_state, empty_info) = aggregate_ci_counts("sha-empty", &[], &[]);
    assert_eq!(empty_state, EvidenceState::Pending);
    assert_eq!(empty_info.total_count, 0);

    let runs = [
        CiCheckRunSample {
            id: 1,
            app_slug: Some("github-actions"),
            name: "test",
            status: "completed",
            conclusion: Some("failure"),
        },
        CiCheckRunSample {
            id: 2,
            app_slug: Some("github-actions"),
            name: "test",
            status: "completed",
            conclusion: Some("success"),
        },
        CiCheckRunSample {
            id: 3,
            app_slug: Some("github-actions"),
            name: "lint",
            status: "completed",
            conclusion: Some("skipped"),
        },
        CiCheckRunSample {
            id: 4,
            app_slug: Some("github-actions"),
            name: "build",
            status: "in_progress",
            conclusion: None,
        },
    ];
    let statuses = [
        CommitStatusSample {
            context: "deploy/preview",
            state: "failure",
        },
        CommitStatusSample {
            context: "deploy/preview",
            state: "success",
        },
    ];
    let (pending_state, pending_info) = aggregate_ci_counts("sha-1", &runs, &statuses);
    assert_eq!(pending_state, EvidenceState::Pending);
    assert_eq!(pending_info.passed_count, 3);
    assert_eq!(pending_info.failed_count, 0);
    assert_eq!(pending_info.pending_count, 1);
    assert_eq!(pending_info.total_count, 4);

    let failed_runs = [
        runs[1],
        runs[3],
        CiCheckRunSample {
            id: 5,
            app_slug: Some("ci"),
            name: "clippy",
            status: "completed",
            conclusion: Some("timed_out"),
        },
    ];
    let (failed_state, failed_info) = aggregate_ci_counts("sha-2", &failed_runs, &[]);
    assert_eq!(failed_state, EvidenceState::Failed);
    assert_eq!(failed_info.passed_count, 1);
    assert_eq!(failed_info.failed_count, 1);
    assert_eq!(failed_info.pending_count, 1);
    assert_eq!(failed_info.total_count, 3);
}

#[test]
fn resolve_pr_merge_state_honors_precedence_and_queue_position() {
    assert_eq!(
        resolve_pr_merge_state(&PrMergeStateInput {
            reverted: true,
            merged: true,
            ..PrMergeStateInput::default()
        }),
        MergeState::Reverted
    );
    assert_eq!(
        resolve_pr_merge_state(&PrMergeStateInput {
            merged: true,
            closed: true,
            ..PrMergeStateInput::default()
        }),
        MergeState::Merged
    );
    assert_eq!(
        resolve_pr_merge_state(&PrMergeStateInput {
            closed: true,
            ..PrMergeStateInput::default()
        }),
        MergeState::Closed
    );
    assert_eq!(
        resolve_pr_merge_state(&PrMergeStateInput {
            draft: true,
            ci_state: Some(EvidenceState::Failed),
            ..PrMergeStateInput::default()
        }),
        MergeState::Draft
    );
    assert_eq!(
        resolve_pr_merge_state(&PrMergeStateInput {
            merge_queue_position: Some(2),
            ci_state: Some(EvidenceState::Pending),
            ..PrMergeStateInput::default()
        }),
        MergeState::InMergeQueue
    );
    assert_eq!(
        resolve_pr_merge_state(&PrMergeStateInput {
            auto_merge_enabled: true,
            ci_state: Some(EvidenceState::Failed),
            ..PrMergeStateInput::default()
        }),
        MergeState::ChecksFailed
    );
    assert_eq!(
        resolve_pr_merge_state(&PrMergeStateInput {
            auto_merge_enabled: true,
            ci_state: Some(EvidenceState::Pending),
            ..PrMergeStateInput::default()
        }),
        MergeState::ChecksRunning
    );
    assert_eq!(
        resolve_pr_merge_state(&PrMergeStateInput {
            auto_merge_enabled: true,
            approved: true,
            ci_state: Some(EvidenceState::Passed),
            ..PrMergeStateInput::default()
        }),
        MergeState::AutoMergeEnabled
    );
    assert_eq!(
        resolve_pr_merge_state(&PrMergeStateInput {
            approved: true,
            ci_state: Some(EvidenceState::Passed),
            ..PrMergeStateInput::default()
        }),
        MergeState::Approved
    );
    assert_eq!(
        resolve_pr_merge_state(&PrMergeStateInput::default()),
        MergeState::Open
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "covers push, force-merge, case-insensitive SHA match, and missing head_sha"
)]
fn latest_verified_ci_requires_matching_pr_head_sha() {
    let sha1 = "1111111111111111111111111111111111111111";
    let sha2 = "2222222222222222222222222222222222222222";
    let ci_check = check(1, CheckKind::CiGreen, true, CheckStatus::Failed);
    let stale_passed_ci = evidence(
        1,
        EvidenceKind::CiSuite,
        EvidenceState::Passed,
        EvidenceTrustLevel::VerifiedExternal,
        100,
        EvidenceDetail::CiSuite(CiSuiteEvidenceInfo {
            head_sha: sha1.to_owned(),
            passed_count: 7,
            failed_count: 0,
            pending_count: 0,
            total_count: 7,
        }),
    );

    // Push to sha2: stale sha1 green CI is omitted from status_line.
    let pr_sha2_open = evidence(
        2,
        EvidenceKind::Pr,
        EvidenceState::Open,
        EvidenceTrustLevel::VerifiedExternal,
        200,
        EvidenceDetail::Pr(PrEvidenceInfo {
            repo: "acme/app".to_owned(),
            number: 42,
            head_sha: Some(sha2.to_owned()),
            merge_commit_sha: None,
            merge_state: MergeState::Open,
            merge_queue_position: None,
        }),
    );
    let ev_push = [stale_passed_ci.clone(), pr_sha2_open];
    let flags_push = derive_flags(&base_flags_input(
        WorkStatus::InReview,
        std::slice::from_ref(&ci_check),
        &[],
        &ev_push,
        &[],
    ));
    assert_eq!(
        compose_status_line(&StatusLineInput {
            stage: WorkStatus::InReview,
            closure_kind: None,
            flags: &flags_push,
            proof: &ProofSummary::default(),
            checks: std::slice::from_ref(&ci_check),
            children: &[],
            evidence: &ev_push,
        }),
        "ci_green · PR #42, waiting for review"
    );

    // Force-merge at sha2: stale sha1 green CI is still omitted.
    let pr_sha2_merged = evidence(
        3,
        EvidenceKind::Pr,
        EvidenceState::Merged,
        EvidenceTrustLevel::VerifiedExternal,
        300,
        EvidenceDetail::Pr(PrEvidenceInfo {
            repo: "acme/app".to_owned(),
            number: 42,
            head_sha: Some(sha2.to_owned()),
            merge_commit_sha: Some("3333333333333333333333333333333333333333".to_owned()),
            merge_state: MergeState::Merged,
            merge_queue_position: None,
        }),
    );
    let ev_force = [stale_passed_ci.clone(), pr_sha2_merged];
    let proof_force = summarize_proof(std::slice::from_ref(&ci_check), &[], &ev_force);
    assert_eq!(
        proof_force.next_missing_proof.as_deref(),
        Some("ci_green failed")
    );
    let flags_force = derive_flags(&base_flags_input(
        WorkStatus::InReview,
        std::slice::from_ref(&ci_check),
        &[],
        &ev_force,
        &[],
    ));
    assert_eq!(
        compose_status_line(&StatusLineInput {
            stage: WorkStatus::InReview,
            closure_kind: None,
            flags: &flags_force,
            proof: &proof_force,
            checks: std::slice::from_ref(&ci_check),
            children: &[],
            evidence: &ev_force,
        }),
        "ci_green · PR #42 merged"
    );

    // Case-insensitive match (uppercase SHA2 vs lowercase sha2) surfaces CI status.
    let ci_sha2_upper = evidence(
        4,
        EvidenceKind::CiSuite,
        EvidenceState::Failed,
        EvidenceTrustLevel::VerifiedExternal,
        310,
        EvidenceDetail::CiSuite(CiSuiteEvidenceInfo {
            head_sha: sha2.to_ascii_uppercase(),
            passed_count: 5,
            failed_count: 2,
            pending_count: 0,
            total_count: 7,
        }),
    );
    let ev_match = [ci_sha2_upper, ev_force[1].clone()];
    let proof_match = summarize_proof(std::slice::from_ref(&ci_check), &[], &ev_match);
    assert_eq!(
        proof_match.next_missing_proof.as_deref(),
        Some("Checks failed, 2 of 7")
    );
    assert_eq!(
        compose_status_line(&StatusLineInput {
            stage: WorkStatus::InReview,
            closure_kind: None,
            flags: &flags_force,
            proof: &proof_match,
            checks: std::slice::from_ref(&ci_check),
            children: &[],
            evidence: &ev_match,
        }),
        "ci_green · PR #42 merged · Checks failed, 2 of 7"
    );

    // When PR head_sha is None, existing CI behavior is preserved.
    let pr_no_sha = evidence(
        5,
        EvidenceKind::Pr,
        EvidenceState::Open,
        EvidenceTrustLevel::VerifiedExternal,
        400,
        EvidenceDetail::Pr(PrEvidenceInfo {
            repo: "acme/app".to_owned(),
            number: 42,
            head_sha: None,
            merge_commit_sha: None,
            merge_state: MergeState::Open,
            merge_queue_position: None,
        }),
    );
    let ev_none = [stale_passed_ci, pr_no_sha];
    let flags_none = derive_flags(&base_flags_input(
        WorkStatus::InReview,
        &[],
        &[],
        &ev_none,
        &[],
    ));
    assert_eq!(
        compose_status_line(&StatusLineInput {
            stage: WorkStatus::InReview,
            closure_kind: None,
            flags: &flags_none,
            proof: &ProofSummary::default(),
            checks: &[],
            children: &[],
            evidence: &ev_none,
        }),
        "PR #42, waiting for review · Checks pass, 7 of 7"
    );
}
