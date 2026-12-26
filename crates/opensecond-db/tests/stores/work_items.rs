// License: PolyForm-Noncommercial-1.0.0

//! Integration tests for [`WorkItemStore`], DoD-gated parent reconciliation, `first_done_at`
//! immutability, pre-ship revert locks, transactional lead sync, evidence pipelines, relations,
//! and legacy store dual-writes.
#![expect(
    clippy::unwrap_used,
    reason = "integration tests unwrap setup and assertions directly"
)]
#![expect(
    clippy::too_many_lines,
    reason = "end-to-end lifecycle tests walk full multi-step state transitions sequentially"
)]

use jiff::SignedDuration;
use opensecond_core::SpaceId;
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::approvals::{ActionKind, Approver, NewApproval, RequestState};
use opensecond_core::delegation::DelegationState;
use opensecond_core::task::{Owner, Status, TaskChange, ThreadAssignee, Who};
use opensecond_core::work_item::{
    ActorKind, AssignmentRole, CheckKind, CheckStatus, ClosureKind, EvidenceKind, EvidenceState,
    EvidenceTrustLevel, MergeState, PrincipalKind, RelationKind, WorkActor, WorkEventKind,
    WorkKind, WorkRefusal, WorkStatus,
};
use opensecond_db::{
    AddRelationInput, AgentStoreError, CreateDelegationBatch, Database, LinkPrBindingInput,
    NewDelegationChild, NewTask, NewWorkCheck, OwnerAcceptInput, RecordEvidenceInput,
    ResolveDoneInput, ResolveDoneOutcome, RevertBeforeShipInput, TransitionStageInput,
    UpdateWorkCheck, UpsertAssignmentInput, WorkItemBoardQuery, WorkItemStoreError,
};
use serde_json::json;

use super::common::{at, database};

fn new_task(title: &str) -> NewTask {
    NewTask {
        title: title.to_owned(),
        owner: Some(Owner::Assistant),
        ..NewTask::default()
    }
}

async fn make_agent(db: &Database, id: &str, name: &str) -> AgentId {
    let agent_id = AgentId::parse(id).unwrap();
    db.agents()
        .create_in_new_room(
            &Agent {
                id: agent_id.clone(),
                name: name.to_owned(),
                dm_room_id: None,
                ..Agent::main()
            },
            at(0),
        )
        .await
        .unwrap();
    agent_id
}

async fn make_issue(db: &Database, title: &str) -> opensecond_core::RoomId {
    let (_, room) = db
        .tasks()
        .create_with_thread(new_task(title), Who::Assistant, at(1))
        .await
        .unwrap();
    room.unwrap().id
}

async fn make_child(
    db: &Database,
    parent_task_id: opensecond_core::task::TaskId,
    title: &str,
) -> (opensecond_core::task::TaskId, opensecond_core::RoomId) {
    let (task, room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                parent: Some(parent_task_id),
                ..new_task(title)
            },
            Who::Assistant,
            at(2),
        )
        .await
        .unwrap();
    (task.id, room.unwrap().id)
}

#[tokio::test]
async fn board_returns_only_top_level_issues_with_backlog_and_done_window() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let tasks = db.tasks();

    let (issue_todo_task, issue_todo_room) = tasks
        .create_with_thread(new_task("Issue todo"), Who::Assistant, at(1))
        .await
        .unwrap();
    let issue_todo_room = issue_todo_room.unwrap();
    let (_sub_task, sub_room) = make_child(&db, issue_todo_task.id, "Subtask").await;
    let (_finding_task, finding_room) = tasks
        .create_with_thread(
            NewTask {
                finding: true,
                parent: Some(issue_todo_task.id),
                ..new_task("Finding")
            },
            Who::Assistant,
            at(2),
        )
        .await
        .unwrap();
    let finding_room = finding_room.unwrap();
    let (_personal_task, personal_room) = tasks
        .create_with_thread(
            NewTask {
                owner: Some(Owner::Person),
                ..new_task("Buy milk")
            },
            Who::Person,
            at(3),
        )
        .await
        .unwrap();
    let personal_room = personal_room.unwrap();
    let (session_task, session_room) = tasks
        .create_with_thread(new_task("Runner session"), Who::Assistant, at(4))
        .await
        .unwrap();
    let session_room = session_room.unwrap();
    assert!(
        tasks
            .set_made_for_session(session_task.id, "r-1")
            .await
            .unwrap()
    );
    assert_eq!(
        wi.get(session_room.id).await.unwrap().unwrap().work_kind,
        WorkKind::SessionTask
    );

    let backlog_room = make_issue(&db, "Backlog item").await;
    let owner = WorkActor::human_owner("owner-1");
    wi.transition_stage(
        TransitionStageInput {
            thread_id: backlog_room,
            to: WorkStatus::Backlog,
            actor: owner.clone(),
            reason: None,
            manual_close: false,
            idempotency_key: None,
        },
        at(5),
    )
    .await
    .unwrap();

    let old_done_room = make_issue(&db, "Old done").await;
    wi.transition_stage(
        TransitionStageInput {
            thread_id: old_done_room,
            to: WorkStatus::Done,
            actor: owner.clone(),
            reason: None,
            manual_close: true,
            idempotency_key: None,
        },
        at(10),
    )
    .await
    .unwrap();

    let recent_done_room = make_issue(&db, "Recent done").await;
    wi.transition_stage(
        TransitionStageInput {
            thread_id: recent_done_room,
            to: WorkStatus::Done,
            actor: owner.clone(),
            reason: None,
            manual_close: true,
            idempotency_key: None,
        },
        at(100),
    )
    .await
    .unwrap();

    let canceled_room = make_issue(&db, "Canceled issue").await;
    wi.transition_stage(
        TransitionStageInput {
            thread_id: canceled_room,
            to: WorkStatus::Canceled,
            actor: owner,
            reason: Some("duplicate".to_owned()),
            manual_close: false,
            idempotency_key: None,
        },
        at(110),
    )
    .await
    .unwrap();

    let board = wi
        .board(&WorkItemBoardQuery {
            space_id: SpaceId::new(1),
            include_backlog: false,
            done_since: at(50),
            build_tracking_enabled: false,
        })
        .await
        .unwrap();

    let todo_ids: Vec<_> = board.todo.iter().map(|s| s.item.thread_id).collect();
    assert_eq!(todo_ids, vec![issue_todo_room.id]);
    assert_eq!(board.backlog, [] as [opensecond_db::WorkItemSnapshot; 0]);
    let done_ids: Vec<_> = board.done.iter().map(|s| s.item.thread_id).collect();
    assert_eq!(done_ids, vec![recent_done_room]);
    assert_eq!(board.older_done_count, 1);
    assert_eq!(board.canceled_count, 1);
    for hidden in [sub_room, finding_room.id, personal_room.id, session_room.id] {
        assert!(!todo_ids.contains(&hidden));
    }

    let with_backlog = wi
        .board(&WorkItemBoardQuery {
            space_id: SpaceId::new(1),
            include_backlog: true,
            done_since: at(50),
            build_tracking_enabled: false,
        })
        .await
        .unwrap();
    assert_eq!(with_backlog.backlog.len(), 1);
    assert_eq!(with_backlog.backlog[0].item.thread_id, backlog_room);
}

#[tokio::test]
async fn dod_gates_done_manual_close_and_demotes_to_in_review() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let builder = make_agent(&db, "builder", "Builder").await;
    let room = make_issue(&db, "Ship feature").await;
    db.tasks()
        .assign_thread(room, &ThreadAssignee::Agent(builder.clone()), at(2))
        .await
        .unwrap();

    // Contributor cannot manually close a 0-check item.
    let contributor = WorkActor::agent("other", false);
    assert!(matches!(
        wi.resolve_done(
            ResolveDoneInput {
                thread_id: room,
                actor: contributor.clone(),
                manual_close: true,
                reason: Some("done".to_owned()),
                idempotency_key: None,
            },
            at(3),
        )
        .await,
        Err(WorkItemStoreError::Refused(
            WorkRefusal::ZeroChecksManualCloseRequired
        ))
    ));

    // Agent lead must supply a non-blank reason for 0-check manual close.
    let lead_agent = WorkActor::agent("builder", false);
    assert!(matches!(
        wi.resolve_done(
            ResolveDoneInput {
                thread_id: room,
                actor: lead_agent.clone(),
                manual_close: true,
                reason: Some("   ".to_owned()),
                idempotency_key: None,
            },
            at(4),
        )
        .await,
        Err(WorkItemStoreError::Refused(
            WorkRefusal::ManualCloseReasonRequired
        ))
    ));

    // Add a required check; resolve_done demotes to InReview instead of bypassing DoD.
    let check = wi
        .add_check(
            NewWorkCheck {
                thread_id: room,
                kind: CheckKind::OwnerAccepted,
                label: "Owner sign-off".to_owned(),
                target_ref: None,
                required: true,
            },
            at(5),
        )
        .await
        .unwrap();

    let demoted = wi
        .resolve_done(
            ResolveDoneInput {
                thread_id: room,
                actor: lead_agent.clone(),
                manual_close: false,
                reason: Some("ready for review".to_owned()),
                idempotency_key: None,
            },
            at(6),
        )
        .await
        .unwrap();
    match demoted {
        ResolveDoneOutcome::DemotedToInReview {
            item,
            pending_check_ids,
            ..
        } => {
            assert_eq!(item.stage, WorkStatus::InReview);
            assert_eq!(pending_check_ids, vec![check.id]);
            assert_eq!(item.first_done_at, None);
        }
        other @ ResolveDoneOutcome::Closed { .. } => panic!("expected demotion, got {other:?}"),
    }

    // Agent cannot satisfy owner_accepted or waive a required check.
    assert!(matches!(
        wi.owner_accept(
            OwnerAcceptInput {
                thread_id: room,
                actor: lead_agent.clone(),
                note: None,
            },
            at(7),
        )
        .await,
        Err(WorkItemStoreError::Refused(WorkRefusal::OwnerRequired))
    ));
    let owner = WorkActor::human_owner("owner-1");
    assert!(matches!(
        wi.update_check(
            check.id,
            UpdateWorkCheck {
                status: Some(CheckStatus::Waived),
                required: None,
                evidence_id: None,
                waive_reason: Some("   ".to_owned()),
            },
            &owner,
            at(8),
        )
        .await,
        Err(WorkItemStoreError::Refused(
            WorkRefusal::WaiveReasonRequired
        ))
    ));

    // Verified human acceptance satisfies check and auto-advances to Done (Verified).
    let accepted = wi
        .owner_accept(
            OwnerAcceptInput {
                thread_id: room,
                actor: owner.clone(),
                note: Some("Looks good".to_owned()),
            },
            at(9),
        )
        .await
        .unwrap();
    assert_eq!(
        accepted.evidence.trust_level,
        EvidenceTrustLevel::VerifiedHuman
    );
    assert_eq!(accepted.check.status, CheckStatus::Passed);
    assert_eq!(accepted.item.stage, WorkStatus::Done);
    assert_eq!(accepted.item.closure_kind, Some(ClosureKind::Verified));
    assert_eq!(accepted.item.first_done_at, Some(at(9)));

    // 0-check manual close by agent lead with reason records ClosureKind::Manual and ManualClose.
    let manual_room = make_issue(&db, "Manual task").await;
    db.tasks()
        .assign_thread(manual_room, &ThreadAssignee::Agent(builder), at(10))
        .await
        .unwrap();
    let closed = wi
        .resolve_done(
            ResolveDoneInput {
                thread_id: manual_room,
                actor: lead_agent,
                manual_close: true,
                reason: Some("completed offline".to_owned()),
                idempotency_key: None,
            },
            at(11),
        )
        .await
        .unwrap();
    match closed {
        ResolveDoneOutcome::Closed {
            item,
            closure_kind,
            event,
        } => {
            assert_eq!(item.stage, WorkStatus::Done);
            assert_eq!(closure_kind, ClosureKind::Manual);
            assert_eq!(event.unwrap().kind, WorkEventKind::ManualClose);
        }
        other @ ResolveDoneOutcome::DemotedToInReview { .. } => {
            panic!("expected close, got {other:?}")
        }
    }
}

#[tokio::test]
async fn pre_ship_revert_preserves_first_done_at_and_shipped_evidence_locks_revert() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let room = make_issue(&db, "Release PR").await;
    let owner = WorkActor::human_owner("owner-1");

    let binding = wi
        .link_pr_binding(
            LinkPrBindingInput {
                thread_id: room,
                repo: "acme/app".to_owned(),
                number: 42,
                external_uri: None,
                actor: owner.clone(),
            },
            at(2),
        )
        .await
        .unwrap();
    assert_eq!(
        binding.evidence.trust_level,
        EvidenceTrustLevel::UnverifiedClaim
    );
    assert_eq!(binding.pr_merged_check.status, CheckStatus::Pending);
    assert_eq!(binding.ci_green_check.status, CheckStatus::Pending);

    // Unverified claims must never satisfy checks.
    assert!(matches!(
        wi.update_check(
            binding.pr_merged_check.id,
            UpdateWorkCheck {
                status: Some(CheckStatus::Passed),
                required: None,
                evidence_id: Some(binding.evidence.id),
                waive_reason: None,
            },
            &owner,
            at(3),
        )
        .await,
        Err(WorkItemStoreError::Refused(
            WorkRefusal::InsufficientEvidenceTrust(
                EvidenceTrustLevel::UnverifiedClaim,
                CheckKind::PrMerged
            )
        ))
    ));

    // Verified CI passes on sha-1, then resets to Pending when head SHA moves to sha-2.
    let ci_v1 = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: room,
                kind: EvidenceKind::CiSuite,
                external_uri: "https://github.com/acme/app/pull/42/checks".to_owned(),
                external_id: Some("github:acme/app#42".to_owned()),
                commit_sha: Some("sha111".to_owned()),
                state: EvidenceState::Passed,
                trust_level: EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "github".to_owned(),
                payload_json: json!({
                    "headSha": "sha111",
                    "passedCount": 7,
                    "failedCount": 0,
                    "pendingCount": 0,
                    "totalCount": 7
                }),
                observed_at: at(4),
                idempotency_key: Some("ci-sha1".to_owned()),
                auto_advance: true,
            },
            at(4),
        )
        .await
        .unwrap();
    assert!(!ci_v1.stale_ignored);
    assert_eq!(
        wi.list_checks(room)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.kind == CheckKind::CiGreen)
            .unwrap()
            .status,
        CheckStatus::Passed
    );

    // Older observation is ignored as stale.
    let stale = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: room,
                kind: EvidenceKind::CiSuite,
                external_uri: "https://github.com/acme/app/pull/42/checks".to_owned(),
                external_id: Some("github:acme/app#42".to_owned()),
                commit_sha: Some("sha000".to_owned()),
                state: EvidenceState::Failed,
                trust_level: EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "github".to_owned(),
                payload_json: json!({
                    "headSha": "sha000",
                    "passedCount": 1,
                    "failedCount": 1,
                    "pendingCount": 0,
                    "totalCount": 2
                }),
                observed_at: at(3),
                idempotency_key: Some("ci-stale".to_owned()),
                auto_advance: true,
            },
            at(5),
        )
        .await
        .unwrap();
    assert!(stale.stale_ignored);

    // Advancing head SHA to sha222 resets ci_green to Pending before applying new counts.
    let ci_v2 = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: room,
                kind: EvidenceKind::CiSuite,
                external_uri: "https://github.com/acme/app/pull/42/checks".to_owned(),
                external_id: Some("github:acme/app#42".to_owned()),
                commit_sha: Some("sha222".to_owned()),
                state: EvidenceState::Pending,
                trust_level: EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "github".to_owned(),
                payload_json: json!({
                    "headSha": "sha222",
                    "passedCount": 2,
                    "failedCount": 0,
                    "pendingCount": 5,
                    "totalCount": 7
                }),
                observed_at: at(6),
                idempotency_key: Some("ci-sha2-pending".to_owned()),
                auto_advance: true,
            },
            at(6),
        )
        .await
        .unwrap();
    assert!(ci_v2.ci_reset_on_sha_advance);
    assert_eq!(
        wi.list_checks(room)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.kind == CheckKind::CiGreen)
            .unwrap()
            .status,
        CheckStatus::Pending
    );

    // Green CI on sha222 + verified PR merge auto-advances to Done (Verified).
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: room,
            kind: EvidenceKind::CiSuite,
            external_uri: "https://github.com/acme/app/pull/42/checks".to_owned(),
            external_id: Some("github:acme/app#42".to_owned()),
            commit_sha: Some("sha222".to_owned()),
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "github".to_owned(),
            payload_json: json!({
                "headSha": "sha222",
                "passedCount": 7,
                "failedCount": 0,
                "pendingCount": 0,
                "totalCount": 7
            }),
            observed_at: at(7),
            idempotency_key: Some("ci-sha2-pass".to_owned()),
            auto_advance: true,
        },
        at(7),
    )
    .await
    .unwrap();
    let merged = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: room,
                kind: EvidenceKind::Pr,
                external_uri: binding.evidence.external_uri.clone(),
                external_id: Some("github:acme/app#42".to_owned()),
                commit_sha: Some("merge999".to_owned()),
                state: EvidenceState::Merged,
                trust_level: EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "github".to_owned(),
                payload_json: json!({
                    "repo": "acme/app",
                    "number": 42,
                    "headSha": "sha222",
                    "mergeCommitSha": "merge999",
                    "mergeState": MergeState::Merged.as_str()
                }),
                observed_at: at(8),
                idempotency_key: Some("pr-merged".to_owned()),
                auto_advance: true,
            },
            at(8),
        )
        .await
        .unwrap();
    assert_eq!(merged.transitioned_to, Some(WorkStatus::Done));
    let done_item = wi.get(room).await.unwrap().unwrap();
    assert_eq!(done_item.closure_kind, Some(ClosureKind::Verified));
    assert_eq!(done_item.first_done_at, Some(at(8)));
    assert_eq!(
        wi.find_threads_by_commit_sha("merge999").await.unwrap(),
        vec![room]
    );

    // Pre-ship revert flips PR evidence to Reverted, pr_merged to Failed, and preserves first_done_at.
    let reverted = wi
        .revert_before_ship(
            RevertBeforeShipInput {
                thread_id: room,
                actor: owner.clone(),
                reason: Some("broke staging".to_owned()),
                reverted_pr_uri: Some(binding.evidence.external_uri.clone()),
                idempotency_key: Some("rev-1".to_owned()),
            },
            at(9),
        )
        .await
        .unwrap();
    assert_eq!(reverted.item.stage, WorkStatus::InReview);
    assert_eq!(reverted.item.first_done_at, Some(at(8)));
    assert_eq!(reverted.item.done_at, Some(at(8)));
    assert_eq!(reverted.item.closure_kind, None);
    assert_eq!(
        reverted.event.unwrap().kind,
        WorkEventKind::RevertedBeforeShip
    );
    assert_eq!(reverted.reverted_evidence_id, Some(binding.evidence.id));
    assert_eq!(
        wi.list_checks(room)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.kind == CheckKind::PrMerged)
            .unwrap()
            .status,
        CheckStatus::Failed
    );

    // Re-merge at at(10): first_done_at stays immutable at at(8).
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: room,
            kind: EvidenceKind::Pr,
            external_uri: binding.evidence.external_uri,
            external_id: Some("github:acme/app#42".to_owned()),
            commit_sha: Some("merge1000".to_owned()),
            state: EvidenceState::Merged,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "github".to_owned(),
            payload_json: json!({
                "repo": "acme/app",
                "number": 42,
                "mergeCommitSha": "merge1000",
                "mergeState": MergeState::Merged.as_str()
            }),
            observed_at: at(10),
            idempotency_key: Some("pr-remerged".to_owned()),
            auto_advance: true,
        },
        at(10),
    )
    .await
    .unwrap();
    assert_eq!(
        wi.get(room).await.unwrap().unwrap().first_done_at,
        Some(at(8))
    );

    // Once verified InBuild evidence arrives, pre-ship revert is permanently refused.
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: room,
            kind: EvidenceKind::InBuild,
            external_uri: "build://mac/1042".to_owned(),
            external_id: None,
            commit_sha: Some("merge1000".to_owned()),
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "ci_release".to_owned(),
            payload_json: json!({
                "platform": "mac",
                "buildNumber": "1042",
                "commitSha": "merge1000"
            }),
            observed_at: at(11),
            idempotency_key: Some("in-build-1042".to_owned()),
            auto_advance: true,
        },
        at(11),
    )
    .await
    .unwrap();
    let snap = wi.get_snapshot(room, true).await.unwrap().unwrap();
    assert!(snap.flags.is_shipped);
    assert_eq!(snap.flags.build_label.as_deref(), Some("In build 1042"));
    assert!(matches!(
        wi.revert_before_ship(
            RevertBeforeShipInput {
                thread_id: room,
                actor: owner,
                reason: Some("too late".to_owned()),
                reverted_pr_uri: None,
                idempotency_key: None,
            },
            at(12),
        )
        .await,
        Err(WorkItemStoreError::Refused(
            WorkRefusal::CannotRevertShippedItem
        ))
    ));
}

#[tokio::test]
async fn parent_reconciliation_handles_all_canceled_and_unmet_parent_checks() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let owner = WorkActor::human_owner("owner-1");

    // Case 1: All required children canceled -> parent stays open with needsDecision.
    let (canceled_parent, canceled_parent_room) = db
        .tasks()
        .create_with_thread(new_task("All canceled parent"), Who::Assistant, at(1))
        .await
        .unwrap();
    let canceled_parent_room = canceled_parent_room.unwrap();
    let (_, c1) = make_child(&db, canceled_parent.id, "Child 1").await;
    let (_, c2) = make_child(&db, canceled_parent.id, "Child 2").await;
    for child in [c1, c2] {
        wi.transition_stage(
            TransitionStageInput {
                thread_id: child,
                to: WorkStatus::Canceled,
                actor: owner.clone(),
                reason: Some("dropped".to_owned()),
                manual_close: false,
                idempotency_key: None,
            },
            at(3),
        )
        .await
        .unwrap();
    }
    let snap_canceled = wi
        .get_snapshot(canceled_parent_room.id, false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snap_canceled.item.stage, WorkStatus::Todo);
    assert!(snap_canceled.flags.needs_decision);
    assert_eq!(
        snap_canceled.flags.needs_decision_reason.as_deref(),
        Some("all_required_children_canceled")
    );

    // Case 2: Parent with an unmet required check does NOT auto-close when children finish.
    let (checked_parent, checked_parent_room) = db
        .tasks()
        .create_with_thread(new_task("Checked parent"), Who::Assistant, at(4))
        .await
        .unwrap();
    let checked_parent_room = checked_parent_room.unwrap();
    wi.add_check(
        NewWorkCheck {
            thread_id: checked_parent_room.id,
            kind: CheckKind::OwnerAccepted,
            label: "Accept launch".to_owned(),
            target_ref: None,
            required: true,
        },
        at(5),
    )
    .await
    .unwrap();
    let (_, b1) = make_child(&db, checked_parent.id, "Child B1").await;
    wi.transition_stage(
        TransitionStageInput {
            thread_id: b1,
            to: WorkStatus::Done,
            actor: owner.clone(),
            reason: None,
            manual_close: true,
            idempotency_key: None,
        },
        at(6),
    )
    .await
    .unwrap();
    assert_eq!(
        wi.get(checked_parent_room.id).await.unwrap().unwrap().stage,
        WorkStatus::Todo
    );

    // Satisfying the parent check closes parent as Verified.
    wi.owner_accept(
        OwnerAcceptInput {
            thread_id: checked_parent_room.id,
            actor: owner.clone(),
            note: Some("Shipped".to_owned()),
        },
        at(7),
    )
    .await
    .unwrap();
    let done_b = wi.get(checked_parent_room.id).await.unwrap().unwrap();
    assert_eq!(done_b.stage, WorkStatus::Done);
    assert_eq!(done_b.closure_kind, Some(ClosureKind::Verified));

    // Reverting child B1 back to InReview never auto-reopens Done parent B.
    let reverted_b1 = wi
        .revert_before_ship(
            RevertBeforeShipInput {
                thread_id: b1,
                actor: owner,
                reason: Some("needs another pass".to_owned()),
                reverted_pr_uri: None,
                idempotency_key: None,
            },
            at(8),
        )
        .await
        .unwrap();
    assert_eq!(reverted_b1.item.stage, WorkStatus::InReview);
    let still_done = wi.get(checked_parent_room.id).await.unwrap().unwrap();
    assert_eq!(still_done.stage, WorkStatus::Done);
    assert_eq!(still_done.first_done_at, Some(at(7)));
}

#[tokio::test]
async fn lead_assignment_syncs_bijection_fence_and_helpers() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let a1 = make_agent(&db, "alpha", "Alpha").await;
    let a2 = make_agent(&db, "beta", "Beta").await;
    let room = make_issue(&db, "Multi-agent item").await;

    let lead = wi
        .upsert_assignment(
            UpsertAssignmentInput {
                thread_id: room,
                principal_kind: PrincipalKind::Agent,
                agent_id: Some(a1.clone()),
                role: AssignmentRole::Lead,
                assigned_by: Some("owner".to_owned()),
            },
            at(2),
        )
        .await
        .unwrap();
    let reviewer = wi
        .upsert_assignment(
            UpsertAssignmentInput {
                thread_id: room,
                principal_kind: PrincipalKind::Agent,
                agent_id: Some(a2.clone()),
                role: AssignmentRole::Reviewer,
                assigned_by: Some("owner".to_owned()),
            },
            at(3),
        )
        .await
        .unwrap();

    // Cannot remove the last lead directly.
    assert!(matches!(
        wi.remove_assignment(lead.id, at(4)).await,
        Err(WorkItemStoreError::CannotRemoveLead(_))
    ));

    // Swapping lead atomically updates bijection columns, fence token, and keeps helper.
    let fence_before = db.tasks().fence_token_of(room).await.unwrap().unwrap();
    let swapped = wi
        .upsert_assignment(
            UpsertAssignmentInput {
                thread_id: room,
                principal_kind: PrincipalKind::Agent,
                agent_id: Some(a2.clone()),
                role: AssignmentRole::Lead,
                assigned_by: Some("owner".to_owned()),
            },
            at(5),
        )
        .await
        .unwrap();
    assert_eq!(swapped.agent_id, Some(a2.clone()));
    assert_eq!(
        db.tasks().assignee_of_room(room).await.unwrap(),
        Some(ThreadAssignee::Agent(a2.clone()))
    );
    assert!(db.tasks().fence_token_of(room).await.unwrap().unwrap() > fence_before);
    assert_eq!(
        wi.list_assignments(room)
            .await
            .unwrap()
            .into_iter()
            .filter(|a| a.role == AssignmentRole::Lead)
            .count(),
        1
    );
    assert_eq!(wi.list_assignments_for_agent(&a2).await.unwrap().len(), 2);

    // Removing helper works.
    wi.remove_assignment(reviewer.id, at(6)).await.unwrap();
    assert_eq!(wi.list_assignments(room).await.unwrap().len(), 1);

    // Legacy assign_thread stays synced with work_item_assignments.
    db.tasks()
        .assign_thread(room, &ThreadAssignee::Human, at(7))
        .await
        .unwrap();
    let leads: Vec<_> = wi
        .list_assignments(room)
        .await
        .unwrap()
        .into_iter()
        .filter(|a| a.role == AssignmentRole::Lead)
        .collect();
    assert_eq!(leads.len(), 1);
    assert_eq!(leads[0].principal_kind, PrincipalKind::Human);
    assert_eq!(leads[0].agent_id, None);
}

#[tokio::test]
async fn relations_enforce_symmetric_acyclicity_ordering_and_regressions() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let owner = WorkActor::human_owner("owner-1");

    let (parent, parent_room) = db
        .tasks()
        .create_with_thread(new_task("Ordered parent"), Who::Assistant, at(1))
        .await
        .unwrap();
    let parent_room = parent_room.unwrap();
    let (_, c1) = make_child(&db, parent.id, "First").await;
    let (_, c2) = make_child(&db, parent.id, "Second").await;

    // Self relation refused.
    assert!(matches!(
        wi.add_relation(
            AddRelationInput {
                from_thread_id: c1,
                to_thread_id: c1,
                kind: RelationKind::DependsOn,
                note: None,
                created_by: "owner".to_owned(),
                actor_kind: ActorKind::Human,
                actor_id: Some("owner".to_owned()),
            },
            at(2),
        )
        .await,
        Err(WorkItemStoreError::Refused(
            WorkRefusal::SelfRelation { .. }
        ))
    ));

    // c2 depends_on c1 -> c1 blocks c2 is fine, c2 blocks c1 creates a symmetric cycle.
    wi.add_relation(
        AddRelationInput {
            from_thread_id: c2,
            to_thread_id: c1,
            kind: RelationKind::DependsOn,
            note: Some("wait for schema".to_owned()),
            created_by: "owner".to_owned(),
            actor_kind: ActorKind::Human,
            actor_id: Some("owner".to_owned()),
        },
        at(3),
    )
    .await
    .unwrap();
    assert!(matches!(
        wi.add_relation(
            AddRelationInput {
                from_thread_id: c2,
                to_thread_id: c1,
                kind: RelationKind::Blocks,
                note: None,
                created_by: "owner".to_owned(),
                actor_kind: ActorKind::Human,
                actor_id: Some("owner".to_owned()),
            },
            at(4),
        )
        .await,
        Err(WorkItemStoreError::Refused(
            WorkRefusal::RelationCycle { .. }
        ))
    ));

    // Detail sorts children topologically (c1 before c2) with handoff note preserved.
    let detail = wi.get_detail(parent_room.id, false).await.unwrap().unwrap();
    let child_ids: Vec<_> = detail.children.iter().map(|c| c.item.thread_id).collect();
    assert_eq!(child_ids, vec![c1, c2]);
    assert_eq!(
        detail.children[1].handoff_note.as_deref(),
        Some("wait for schema")
    );

    // regression_of keeps original Done item intact, writes events on both endpoints, and sets
    // derived regression_found = true.
    let orig = make_issue(&db, "Original").await;
    wi.transition_stage(
        TransitionStageInput {
            thread_id: orig,
            to: WorkStatus::Done,
            actor: owner.clone(),
            reason: None,
            manual_close: true,
            idempotency_key: None,
        },
        at(5),
    )
    .await
    .unwrap();
    let follow_up = make_issue(&db, "Fix regression").await;
    wi.add_relation(
        AddRelationInput {
            from_thread_id: follow_up,
            to_thread_id: orig,
            kind: RelationKind::RegressionOf,
            note: Some("crash on launch".to_owned()),
            created_by: "owner".to_owned(),
            actor_kind: ActorKind::Human,
            actor_id: Some("owner".to_owned()),
        },
        at(6),
    )
    .await
    .unwrap();

    let orig_snap = wi.get_snapshot(orig, false).await.unwrap().unwrap();
    assert_eq!(orig_snap.item.stage, WorkStatus::Done);
    assert!(orig_snap.flags.regression_found);
    assert!(
        wi.list_events(orig)
            .await
            .unwrap()
            .iter()
            .any(|e| e.kind == WorkEventKind::RegressionLinked)
    );
    assert!(
        wi.list_events(follow_up)
            .await
            .unwrap()
            .iter()
            .any(|e| e.kind == WorkEventKind::RegressionLinked)
    );
}

#[tokio::test]
async fn delegation_completed_moves_unverified_child_to_in_review_and_verified_to_done() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let lead = make_agent(&db, "lead", "Lead").await;
    let worker = make_agent(&db, "worker", "Worker").await;
    let parent = make_issue(&db, "Delegated parent").await;
    db.tasks()
        .assign_thread(parent, &ThreadAssignee::Agent(lead.clone()), at(1))
        .await
        .unwrap();

    let batch = db
        .delegation()
        .create_delegation_batch(
            CreateDelegationBatch {
                group_id: "grp-1".to_owned(),
                parent_thread_id: parent,
                delegated_by_agent_id: lead,
                rollup_policy: opensecond_core::delegation::RollupPolicy::OnAllSiblingsTerminal,
                dependency_failure_policy:
                    opensecond_core::delegation::DependencyFailurePolicy::BlockDependents,
                fail_fast: false,
                suspend_parent: false,
                summary_title: Some("Fan-out".to_owned()),
                allow_reentry: false,
                is_human_caller: true,
                children: vec![
                    NewDelegationChild {
                        title: "Unverified child".to_owned(),
                        brief: String::new(),
                        assignee_agent_id: worker.clone(),
                        guest: false,
                        budget_allocated_cents: None,
                        depends_on_indices: Vec::new(),
                        runtime_kind: None,
                    },
                    NewDelegationChild {
                        title: "Verified child".to_owned(),
                        brief: String::new(),
                        assignee_agent_id: worker,
                        guest: false,
                        budget_allocated_cents: None,
                        depends_on_indices: Vec::new(),
                        runtime_kind: None,
                    },
                ],
                hold_ids: Vec::new(),
            },
            at(2),
        )
        .await
        .unwrap();

    let c_unverified = batch.children[0].thread_id;
    let c_verified = batch.children[1].thread_id;

    // 0-check delegated child completes turn -> lands in InReview (not Done), legacy status Working.
    db.delegation()
        .transition_state(c_unverified, DelegationState::Running, None, at(3))
        .await
        .unwrap();
    db.delegation()
        .transition_state(
            c_unverified,
            DelegationState::Completed,
            Some("finished"),
            at(4),
        )
        .await
        .unwrap();
    let unv = wi.get(c_unverified).await.unwrap().unwrap();
    assert_eq!(unv.stage, WorkStatus::InReview);
    assert_eq!(unv.legacy_status, "working");
    assert_eq!(unv.first_done_at, None);

    // Verified child with satisfied artifact_attached check (auto_advance: false keeps it
    // Working) transitions cleanly to Done (Verified) when DelegationState::Completed runs.
    db.delegation()
        .transition_state(c_verified, DelegationState::Running, None, at(3))
        .await
        .unwrap();
    wi.add_check(
        NewWorkCheck {
            thread_id: c_verified,
            kind: CheckKind::ArtifactAttached,
            label: "Report artifact".to_owned(),
            target_ref: None,
            required: true,
        },
        at(4),
    )
    .await
    .unwrap();
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: c_verified,
            kind: EvidenceKind::Artifact,
            external_uri: "file:///artifacts/report.pdf".to_owned(),
            external_id: None,
            commit_sha: None,
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::KernelObserved,
            source_plugin: "kernel".to_owned(),
            payload_json: json!({}),
            observed_at: at(4),
            idempotency_key: Some("artifact-verified".to_owned()),
            auto_advance: false,
        },
        at(4),
    )
    .await
    .unwrap();
    assert_eq!(
        wi.get(c_verified).await.unwrap().unwrap().stage,
        WorkStatus::Working
    );
    db.delegation()
        .transition_state(
            c_verified,
            DelegationState::Completed,
            Some("shipped"),
            at(5),
        )
        .await
        .unwrap();
    let ver = wi.get(c_verified).await.unwrap().unwrap();
    assert_eq!(ver.stage, WorkStatus::Done);
    assert_eq!(ver.closure_kind, Some(ClosureKind::Verified));
    assert!(ver.first_done_at.is_some());
}

#[tokio::test]
async fn legacy_task_store_preserves_first_done_at_and_dual_writes_work_item_state() {
    let (_dir, db) = database().await;
    let tasks = db.tasks();
    let wi = db.work_items();

    let (t, room) = tasks
        .create_with_thread(new_task("Dual write task"), Who::Assistant, at(1))
        .await
        .unwrap();
    let room = room.unwrap();
    assert_eq!(
        wi.get(room.id).await.unwrap().unwrap().stage,
        WorkStatus::Todo
    );
    assert_eq!(
        wi.get(room.id).await.unwrap().unwrap().work_kind,
        WorkKind::Issue
    );

    tasks
        .update(
            t.id,
            TaskChange::status(Status::Done),
            Who::Person,
            None,
            at(2),
        )
        .await
        .unwrap();
    assert_eq!(
        wi.get(room.id).await.unwrap().unwrap().first_done_at,
        Some(at(2))
    );

    // Legacy reopen must NOT wipe done_at or first_done_at.
    tasks
        .update(
            t.id,
            TaskChange::status(Status::Working),
            Who::Person,
            None,
            at(3),
        )
        .await
        .unwrap();
    let reopened = wi.get(room.id).await.unwrap().unwrap();
    assert_eq!(reopened.stage, WorkStatus::Working);
    assert_eq!(reopened.first_done_at, Some(at(2)));
    assert_eq!(reopened.done_at, Some(at(2)));

    // Completing again preserves the original first_done_at.
    tasks
        .update(
            t.id,
            TaskChange::status(Status::Done),
            Who::Person,
            None,
            at(4) + SignedDuration::from_secs(1),
        )
        .await
        .unwrap();
    assert_eq!(
        wi.get(room.id).await.unwrap().unwrap().first_done_at,
        Some(at(2))
    );

    // done_on must not overwrite existing first_done_at.
    assert!(tasks.done_on(t.id, at(10)).await.unwrap());
    assert_eq!(
        wi.get(room.id).await.unwrap().unwrap().first_done_at,
        Some(at(2))
    );

    // ask() keeps work_status active (working) while dual-writing legacy waiting.
    let (asked_task, asked_room) = tasks
        .create_with_thread(new_task("Ask item"), Who::Assistant, at(11))
        .await
        .unwrap();
    let asked_room = asked_room.unwrap();
    tasks
        .ask(
            asked_task.id,
            "Deploy?".to_owned(),
            "Approve".to_owned(),
            None,
            "Proceed?",
            Who::Assistant,
            at(12),
        )
        .await
        .unwrap();
    let asked_wi = wi.get(asked_room.id).await.unwrap().unwrap();
    assert_eq!(asked_wi.legacy_status, "waiting");
    assert_eq!(asked_wi.stage, WorkStatus::Working);
}

#[tokio::test]
async fn update_check_enforces_evidence_ownership_actor_guards_and_add_check_preserves_required() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let builder = make_agent(&db, "builder", "Builder").await;
    let room = make_issue(&db, "Guarded checks").await;
    let other_room = make_issue(&db, "Foreign thread").await;
    db.tasks()
        .assign_thread(room, &ThreadAssignee::Agent(builder), at(1))
        .await
        .unwrap();

    let foreign_ev = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: other_room,
                kind: EvidenceKind::Artifact,
                external_uri: "file:///foreign.txt".to_owned(),
                external_id: None,
                commit_sha: None,
                state: EvidenceState::Passed,
                trust_level: EvidenceTrustLevel::KernelObserved,
                source_plugin: "kernel".to_owned(),
                payload_json: json!({}),
                observed_at: at(2),
                idempotency_key: None,
                auto_advance: false,
            },
            at(2),
        )
        .await
        .unwrap()
        .evidence;
    let local_ev = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: room,
                kind: EvidenceKind::Artifact,
                external_uri: "file:///local.txt".to_owned(),
                external_id: None,
                commit_sha: None,
                state: EvidenceState::Passed,
                trust_level: EvidenceTrustLevel::KernelObserved,
                source_plugin: "kernel".to_owned(),
                payload_json: json!({}),
                observed_at: at(2),
                idempotency_key: None,
                auto_advance: false,
            },
            at(2),
        )
        .await
        .unwrap()
        .evidence;

    let req_check = wi
        .add_check(
            NewWorkCheck {
                thread_id: room,
                kind: CheckKind::ArtifactAttached,
                label: "Required artifact".to_owned(),
                target_ref: None,
                required: true,
            },
            at(3),
        )
        .await
        .unwrap();
    let opt_check = wi
        .add_check(
            NewWorkCheck {
                thread_id: room,
                kind: CheckKind::Custom,
                label: "Optional note".to_owned(),
                target_ref: None,
                required: false,
            },
            at(3),
        )
        .await
        .unwrap();
    let owner_check = wi
        .add_check(
            NewWorkCheck {
                thread_id: room,
                kind: CheckKind::OwnerAccepted,
                label: "Owner sign-off".to_owned(),
                target_ref: None,
                required: true,
            },
            at(3),
        )
        .await
        .unwrap();

    let owner = WorkActor::human_owner("owner-1");
    let lead = WorkActor::agent("builder", false);
    let contributor = WorkActor::agent("helper", false);

    // Foreign-thread and missing evidence IDs return RecordNotFound("evidence") on any status.
    for status in [
        CheckStatus::Passed,
        CheckStatus::Pending,
        CheckStatus::Failed,
    ] {
        assert!(matches!(
            wi.update_check(
                req_check.id,
                UpdateWorkCheck {
                    status: Some(status),
                    required: None,
                    evidence_id: Some(foreign_ev.id),
                    waive_reason: None,
                },
                &owner,
                at(4),
            )
            .await,
            Err(WorkItemStoreError::RecordNotFound {
                kind: "evidence",
                id
            }) if id == foreign_ev.id
        ));
        assert!(matches!(
            wi.update_check(
                req_check.id,
                UpdateWorkCheck {
                    status: Some(status),
                    required: None,
                    evidence_id: Some(99_999),
                    waive_reason: None,
                },
                &owner,
                at(4),
            )
            .await,
            Err(WorkItemStoreError::RecordNotFound {
                kind: "evidence",
                id: 99_999
            })
        ));
    }

    // Contributor cannot reset an optional check; lead can.
    assert!(matches!(
        wi.update_check(
            opt_check.id,
            UpdateWorkCheck {
                status: Some(CheckStatus::Failed),
                required: None,
                evidence_id: None,
                waive_reason: None,
            },
            &contributor,
            at(5),
        )
        .await,
        Err(WorkItemStoreError::Refused(
            WorkRefusal::LeadOrOwnerRequired
        ))
    ));
    let lead_failed = wi
        .update_check(
            opt_check.id,
            UpdateWorkCheck {
                status: Some(CheckStatus::Failed),
                required: None,
                evidence_id: None,
                waive_reason: None,
            },
            &lead,
            at(5),
        )
        .await
        .unwrap();
    assert_eq!(lead_failed.status, CheckStatus::Failed);

    // Lead cannot reset OwnerAccepted, Waived, or required Passed checks; owner can.
    assert!(matches!(
        wi.update_check(
            owner_check.id,
            UpdateWorkCheck {
                status: Some(CheckStatus::Pending),
                required: None,
                evidence_id: None,
                waive_reason: None,
            },
            &lead,
            at(6),
        )
        .await,
        Err(WorkItemStoreError::Refused(WorkRefusal::OwnerRequired))
    ));
    wi.update_check(
        opt_check.id,
        UpdateWorkCheck {
            status: Some(CheckStatus::Waived),
            required: None,
            evidence_id: None,
            waive_reason: Some("not needed".to_owned()),
        },
        &owner,
        at(6),
    )
    .await
    .unwrap();
    assert!(matches!(
        wi.update_check(
            opt_check.id,
            UpdateWorkCheck {
                status: Some(CheckStatus::Pending),
                required: None,
                evidence_id: None,
                waive_reason: None,
            },
            &lead,
            at(7),
        )
        .await,
        Err(WorkItemStoreError::Refused(WorkRefusal::OwnerRequired))
    ));
    wi.update_check(
        req_check.id,
        UpdateWorkCheck {
            status: Some(CheckStatus::Passed),
            required: None,
            evidence_id: Some(local_ev.id),
            waive_reason: None,
        },
        &lead,
        at(7),
    )
    .await
    .unwrap();
    assert!(matches!(
        wi.update_check(
            req_check.id,
            UpdateWorkCheck {
                status: Some(CheckStatus::Pending),
                required: None,
                evidence_id: None,
                waive_reason: None,
            },
            &lead,
            at(8),
        )
        .await,
        Err(WorkItemStoreError::Refused(WorkRefusal::OwnerRequired))
    ));
    assert_eq!(
        wi.update_check(
            req_check.id,
            UpdateWorkCheck {
                status: Some(CheckStatus::Pending),
                required: None,
                evidence_id: None,
                waive_reason: None,
            },
            &owner,
            at(9),
        )
        .await
        .unwrap()
        .status,
        CheckStatus::Pending
    );

    // add_check upsert must never downgrade required=true to false; owner update_check can.
    let upserted = wi
        .add_check(
            NewWorkCheck {
                thread_id: room,
                kind: CheckKind::ArtifactAttached,
                label: "Renamed artifact".to_owned(),
                target_ref: None,
                required: false,
            },
            at(10),
        )
        .await
        .unwrap();
    assert!(upserted.required);
    assert_eq!(upserted.label, "Renamed artifact");
    let lowered = wi
        .update_check(
            req_check.id,
            UpdateWorkCheck {
                status: None,
                required: Some(false),
                evidence_id: None,
                waive_reason: None,
            },
            &owner,
            at(11),
        )
        .await
        .unwrap();
    assert!(!lowered.required);
}

#[tokio::test]
async fn actor_from_lead_check_ignores_caller_claimed_is_lead_and_fails_closed() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let builder = make_agent(&db, "builder", "Builder").await;
    let room = make_issue(&db, "Lead spoofing check").await;
    db.tasks()
        .assign_thread(room, &ThreadAssignee::Agent(builder), at(1))
        .await
        .unwrap();
    let opt_check = wi
        .add_check(
            NewWorkCheck {
                thread_id: room,
                kind: CheckKind::Custom,
                label: "Optional".to_owned(),
                target_ref: None,
                required: false,
            },
            at(2),
        )
        .await
        .unwrap();

    // Impostor claiming is_lead=true is rejected everywhere.
    let impostor = WorkActor::agent("impostor", true);
    assert!(matches!(
        wi.resolve_done(
            ResolveDoneInput {
                thread_id: room,
                actor: impostor.clone(),
                manual_close: true,
                reason: Some("spoof".to_owned()),
                idempotency_key: None,
            },
            at(3),
        )
        .await,
        Err(WorkItemStoreError::Refused(
            WorkRefusal::ZeroChecksManualCloseRequired
        ))
    ));
    assert!(matches!(
        wi.delete_check(opt_check.id, &impostor, at(3)).await,
        Err(WorkItemStoreError::Refused(
            WorkRefusal::LeadOrOwnerRequired
        ))
    ));

    // Actual DB lead (even with caller is_lead=false) succeeds.
    let real_lead = WorkActor::agent("builder", false);
    wi.delete_check(opt_check.id, &real_lead, at(4))
        .await
        .unwrap();
    let closed = wi
        .resolve_done(
            ResolveDoneInput {
                thread_id: room,
                actor: real_lead,
                manual_close: true,
                reason: Some("completed".to_owned()),
                idempotency_key: None,
            },
            at(5),
        )
        .await
        .unwrap();
    assert!(matches!(closed, ResolveDoneOutcome::Closed { .. }));

    // Reassign to Human lead; agent claiming is_lead=true still cannot revert.
    db.tasks()
        .assign_thread(room, &ThreadAssignee::Human, at(6))
        .await
        .unwrap();
    assert!(matches!(
        wi.revert_before_ship(
            RevertBeforeShipInput {
                thread_id: room,
                actor: impostor,
                reason: Some("spoof revert".to_owned()),
                reverted_pr_uri: None,
                idempotency_key: None,
            },
            at(7),
        )
        .await,
        Err(WorkItemStoreError::Refused(
            WorkRefusal::LeadOrOwnerRequired
        ))
    ));
}

#[tokio::test]
async fn record_evidence_refuses_verified_to_unverified_trust_downgrade() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let room = make_issue(&db, "Trust downgrade").await;
    let uri = "https://github.com/acme/app/pull/99";

    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: room,
            kind: EvidenceKind::Pr,
            external_uri: uri.to_owned(),
            external_id: Some("github:acme/app#99".to_owned()),
            commit_sha: Some("abc123".to_owned()),
            state: EvidenceState::Merged,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "github".to_owned(),
            payload_json: json!({
                "repo": "acme/app",
                "number": 99,
                "mergeCommitSha": "abc123",
                "mergeState": MergeState::Merged.as_str()
            }),
            observed_at: at(5),
            idempotency_key: Some("pr-99-verified".to_owned()),
            auto_advance: false,
        },
        at(5),
    )
    .await
    .unwrap();

    // Both newer and older UnverifiedClaim updates are refused without mutating the row.
    for obs in [at(6), at(4)] {
        assert!(matches!(
            wi.record_evidence(
                RecordEvidenceInput {
                    thread_id: room,
                    kind: EvidenceKind::Pr,
                    external_uri: uri.to_owned(),
                    external_id: Some("github:acme/app#99".to_owned()),
                    commit_sha: Some("deadbeef".to_owned()),
                    state: EvidenceState::Open,
                    trust_level: EvidenceTrustLevel::UnverifiedClaim,
                    source_plugin: "agent".to_owned(),
                    payload_json: json!({}),
                    observed_at: obs,
                    idempotency_key: None,
                    auto_advance: false,
                },
                at(7),
            )
            .await,
            Err(WorkItemStoreError::Conflict(_))
        ));
    }

    let list = wi.list_evidence(room).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].trust_level, EvidenceTrustLevel::VerifiedExternal);
    assert_eq!(list[0].state, EvidenceState::Merged);
    assert_eq!(list[0].commit_sha.as_deref(), Some("abc123"));
}

#[tokio::test]
async fn record_evidence_ci_head_sha_reset_handles_trust_different_uris_and_open_pr() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let owner = WorkActor::human_owner("owner-1");
    let room = make_issue(&db, "CI SHA reset").await;

    let ci_check = wi
        .add_check(
            NewWorkCheck {
                thread_id: room,
                kind: CheckKind::CiGreen,
                label: "CI green".to_owned(),
                target_ref: Some("github:acme/app#7".to_owned()),
                required: true,
            },
            at(1),
        )
        .await
        .unwrap();
    let waived_ci = wi
        .add_check(
            NewWorkCheck {
                thread_id: room,
                kind: CheckKind::CiGreen,
                label: "Legacy CI".to_owned(),
                target_ref: Some("github:acme/app#7-legacy".to_owned()),
                required: false,
            },
            at(1),
        )
        .await
        .unwrap();
    wi.update_check(
        waived_ci.id,
        UpdateWorkCheck {
            status: Some(CheckStatus::Waived),
            required: None,
            evidence_id: None,
            waive_reason: Some("ignored".to_owned()),
        },
        &owner,
        at(1),
    )
    .await
    .unwrap();

    // Pass ci_check on sha-1 via URI A.
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: room,
            kind: EvidenceKind::CiSuite,
            external_uri: "https://github.com/acme/app/actions/runs/1".to_owned(),
            external_id: Some("github:acme/app#7".to_owned()),
            commit_sha: Some("sha1".to_owned()),
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "github".to_owned(),
            payload_json: json!({
                "headSha": "sha1",
                "passedCount": 3,
                "failedCount": 0,
                "pendingCount": 0,
                "totalCount": 3
            }),
            observed_at: at(2),
            idempotency_key: None,
            auto_advance: false,
        },
        at(2),
    )
    .await
    .unwrap();
    assert_eq!(
        wi.list_checks(room)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.id == ci_check.id)
            .unwrap()
            .status,
        CheckStatus::Passed
    );

    // UnverifiedClaim CiSuite with a new SHA must NOT reset ci_green.
    let unv_ci = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: room,
                kind: EvidenceKind::CiSuite,
                external_uri: "https://example.invalid/spoof-ci".to_owned(),
                external_id: Some("github:acme/app#7".to_owned()),
                commit_sha: Some("sha-spoof".to_owned()),
                state: EvidenceState::Pending,
                trust_level: EvidenceTrustLevel::UnverifiedClaim,
                source_plugin: "agent".to_owned(),
                payload_json: json!({
                    "headSha": "sha-spoof",
                    "passedCount": 0,
                    "failedCount": 0,
                    "pendingCount": 1,
                    "totalCount": 1
                }),
                observed_at: at(3),
                idempotency_key: None,
                auto_advance: false,
            },
            at(3),
        )
        .await
        .unwrap();
    assert!(!unv_ci.ci_reset_on_sha_advance);
    assert_eq!(
        wi.list_checks(room)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.id == ci_check.id)
            .unwrap()
            .status,
        CheckStatus::Passed
    );

    // Verified CiSuite at a DIFFERENT URI with sha-2 resets ci_green satisfied by URI A.
    let diff_uri = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: room,
                kind: EvidenceKind::CiSuite,
                external_uri: "https://github.com/acme/app/actions/runs/2".to_owned(),
                external_id: Some("github:acme/app#7".to_owned()),
                commit_sha: Some("sha2".to_owned()),
                state: EvidenceState::Pending,
                trust_level: EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "github".to_owned(),
                payload_json: json!({
                    "headSha": "sha2",
                    "passedCount": 1,
                    "failedCount": 0,
                    "pendingCount": 2,
                    "totalCount": 3
                }),
                observed_at: at(4),
                idempotency_key: None,
                auto_advance: false,
            },
            at(4),
        )
        .await
        .unwrap();
    assert!(diff_uri.ci_reset_on_sha_advance);
    assert_eq!(
        wi.list_checks(room)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.id == ci_check.id)
            .unwrap()
            .status,
        CheckStatus::Pending
    );

    // Pass ci_green on sha-2, then advance head_sha via verified open PR to sha-3.
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: room,
            kind: EvidenceKind::CiSuite,
            external_uri: "https://github.com/acme/app/actions/runs/2".to_owned(),
            external_id: Some("github:acme/app#7".to_owned()),
            commit_sha: Some("sha2".to_owned()),
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "github".to_owned(),
            payload_json: json!({
                "headSha": "sha2",
                "passedCount": 3,
                "failedCount": 0,
                "pendingCount": 0,
                "totalCount": 3
            }),
            observed_at: at(5),
            idempotency_key: None,
            auto_advance: false,
        },
        at(5),
    )
    .await
    .unwrap();
    let open_pr = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: room,
                kind: EvidenceKind::Pr,
                external_uri: "https://github.com/acme/app/pull/7".to_owned(),
                external_id: Some("github:acme/app#7".to_owned()),
                commit_sha: Some("sha3".to_owned()),
                state: EvidenceState::Open,
                trust_level: EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "github".to_owned(),
                payload_json: json!({
                    "repo": "acme/app",
                    "number": 7,
                    "headSha": "sha3",
                    "mergeState": MergeState::Open.as_str()
                }),
                observed_at: at(6),
                idempotency_key: None,
                auto_advance: false,
            },
            at(6),
        )
        .await
        .unwrap();
    assert!(open_pr.ci_reset_on_sha_advance);
    let checks_after = wi.list_checks(room).await.unwrap();
    assert_eq!(
        checks_after
            .iter()
            .find(|c| c.id == ci_check.id)
            .unwrap()
            .status,
        CheckStatus::Pending
    );
    assert_eq!(
        checks_after
            .iter()
            .find(|c| c.id == waived_ci.id)
            .unwrap()
            .status,
        CheckStatus::Waived
    );
}

#[tokio::test]
async fn agent_delete_rejects_agent_with_helper_work_item_assignment() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let reviewer = make_agent(&db, "reviewer", "Reviewer").await;
    let room = make_issue(&db, "Helper guard").await;

    let row = wi
        .upsert_assignment(
            UpsertAssignmentInput {
                thread_id: room,
                principal_kind: PrincipalKind::Agent,
                agent_id: Some(reviewer.clone()),
                role: AssignmentRole::Reviewer,
                assigned_by: Some("owner".to_owned()),
            },
            at(2),
        )
        .await
        .unwrap();

    assert!(matches!(
        db.agents().delete(&reviewer).await,
        Err(AgentStoreError::HasTasks(id)) if id == reviewer
    ));

    wi.remove_assignment(row.id, at(3)).await.unwrap();
    assert!(db.agents().delete(&reviewer).await.unwrap());
}

#[tokio::test]
async fn lifecycle_edge_cases_dual_write_merged_pr_same_lead_noop_and_empty_required_children() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let tasks = db.tasks();
    let owner = WorkActor::human_owner("owner-1");

    // 1. Dual-write preserves legacy 'waiting' during draft PR (Todo->Working) and ready PR
    // (Working->InReview). (revert_before_ship waiting preservation is unit-tested in mutations.rs.)
    let (asked_task, asked_room) = tasks
        .create_with_thread(new_task("Waiting PR"), Who::Assistant, at(1))
        .await
        .unwrap();
    let asked_room = asked_room.unwrap().id;
    tasks
        .ask(
            asked_task.id,
            "Question?".to_owned(),
            "Approve".to_owned(),
            None,
            "Approve?",
            Who::Assistant,
            at(2),
        )
        .await
        .unwrap();
    wi.transition_stage(
        TransitionStageInput {
            thread_id: asked_room,
            to: WorkStatus::Todo,
            actor: owner.clone(),
            reason: None,
            manual_close: false,
            idempotency_key: None,
        },
        at(3),
    )
    .await
    .unwrap();
    wi.add_check(
        NewWorkCheck {
            thread_id: asked_room,
            kind: CheckKind::OwnerAccepted,
            label: "Owner sign-off".to_owned(),
            target_ref: None,
            required: true,
        },
        at(3),
    )
    .await
    .unwrap();
    let draft_adv = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: asked_room,
                kind: EvidenceKind::Pr,
                external_uri: "https://github.com/acme/app/pull/10".to_owned(),
                external_id: Some("github:acme/app#10".to_owned()),
                commit_sha: Some("d1".to_owned()),
                state: EvidenceState::Open,
                trust_level: EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "github".to_owned(),
                payload_json: json!({
                    "repo": "acme/app",
                    "number": 10,
                    "headSha": "d1",
                    "mergeState": MergeState::Draft.as_str()
                }),
                observed_at: at(4),
                idempotency_key: None,
                auto_advance: true,
            },
            at(4),
        )
        .await
        .unwrap();
    assert_eq!(draft_adv.transitioned_to, Some(WorkStatus::Working));
    assert_eq!(
        wi.get(asked_room).await.unwrap().unwrap().legacy_status,
        "waiting"
    );
    let ready_adv = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: asked_room,
                kind: EvidenceKind::Pr,
                external_uri: "https://github.com/acme/app/pull/10".to_owned(),
                external_id: Some("github:acme/app#10".to_owned()),
                commit_sha: Some("d1".to_owned()),
                state: EvidenceState::Open,
                trust_level: EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "github".to_owned(),
                payload_json: json!({
                    "repo": "acme/app",
                    "number": 10,
                    "headSha": "d1",
                    "mergeState": MergeState::Open.as_str()
                }),
                observed_at: at(5),
                idempotency_key: None,
                auto_advance: true,
            },
            at(5),
        )
        .await
        .unwrap();
    assert_eq!(ready_adv.transitioned_to, Some(WorkStatus::InReview));
    assert_eq!(
        wi.get(asked_room).await.unwrap().unwrap().legacy_status,
        "waiting"
    );

    // 2. Verified merged PR with other required checks unmet advances Todo/Working -> InReview.
    for (title, start_working, pr_num) in [
        ("Merged from todo", false, 11),
        ("Merged from working", true, 12),
    ] {
        let room = make_issue(&db, title).await;
        if start_working {
            wi.transition_stage(
                TransitionStageInput {
                    thread_id: room,
                    to: WorkStatus::Working,
                    actor: owner.clone(),
                    reason: None,
                    manual_close: false,
                    idempotency_key: None,
                },
                at(10),
            )
            .await
            .unwrap();
        }
        wi.add_check(
            NewWorkCheck {
                thread_id: room,
                kind: CheckKind::PrMerged,
                label: "PR merged".to_owned(),
                target_ref: Some(format!("github:acme/app#{pr_num}")),
                required: true,
            },
            at(10),
        )
        .await
        .unwrap();
        wi.add_check(
            NewWorkCheck {
                thread_id: room,
                kind: CheckKind::OwnerAccepted,
                label: "Owner sign-off".to_owned(),
                target_ref: None,
                required: true,
            },
            at(10),
        )
        .await
        .unwrap();
        let merged = wi
            .record_evidence(
                RecordEvidenceInput {
                    thread_id: room,
                    kind: EvidenceKind::Pr,
                    external_uri: format!("https://github.com/acme/app/pull/{pr_num}"),
                    external_id: Some(format!("github:acme/app#{pr_num}")),
                    commit_sha: Some(format!("m{pr_num}")),
                    state: EvidenceState::Merged,
                    trust_level: EvidenceTrustLevel::VerifiedExternal,
                    source_plugin: "github".to_owned(),
                    payload_json: json!({
                        "repo": "acme/app",
                        "number": pr_num,
                        "mergeCommitSha": format!("m{pr_num}"),
                        "mergeState": MergeState::Merged.as_str()
                    }),
                    observed_at: at(11),
                    idempotency_key: None,
                    auto_advance: true,
                },
                at(11),
            )
            .await
            .unwrap();
        assert_eq!(merged.transitioned_to, Some(WorkStatus::InReview));
        assert_eq!(
            wi.get(room).await.unwrap().unwrap().stage,
            WorkStatus::InReview
        );
    }

    // 3. Same-lead upsert_assignment is a no-op (no fence bump, no approval withdrawal, no event).
    let alpha = make_agent(&db, "alpha", "Alpha").await;
    let (lead_task, lead_room) = tasks
        .create_with_thread(new_task("Same lead"), Who::Assistant, at(12))
        .await
        .unwrap();
    let lead_room = lead_room.unwrap().id;
    let first_lead = wi
        .upsert_assignment(
            UpsertAssignmentInput {
                thread_id: lead_room,
                principal_kind: PrincipalKind::Agent,
                agent_id: Some(alpha.clone()),
                role: AssignmentRole::Lead,
                assigned_by: Some("owner".to_owned()),
            },
            at(13),
        )
        .await
        .unwrap();
    let fence_before = tasks.fence_token_of(lead_room).await.unwrap().unwrap();
    let (approval, _) = db
        .approvals()
        .create_or_find_pending(
            &NewApproval {
                agent: alpha.clone(),
                kind: ActionKind::Post,
                target: "blog".to_owned(),
                summary: "Publish".to_owned(),
                text: Some("hello".to_owned()),
                files: Vec::new(),
                approver: Approver::Owner,
                amount_cents: None,
                task: Some(lead_task.id),
                guest_routed: false,
            },
            at(14),
        )
        .await
        .unwrap();
    db.approvals()
        .bind_execution(approval.id, None, None, Some(fence_before))
        .await
        .unwrap();
    let events_before = wi
        .list_events(lead_room)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == WorkEventKind::AssigneeChanged)
        .count();

    let repeat_lead = wi
        .upsert_assignment(
            UpsertAssignmentInput {
                thread_id: lead_room,
                principal_kind: PrincipalKind::Agent,
                agent_id: Some(alpha),
                role: AssignmentRole::Lead,
                assigned_by: Some("owner".to_owned()),
            },
            at(15),
        )
        .await
        .unwrap();
    assert_eq!(repeat_lead.id, first_lead.id);
    assert_eq!(
        tasks.fence_token_of(lead_room).await.unwrap().unwrap(),
        fence_before
    );
    assert_eq!(
        db.approvals()
            .get(approval.id)
            .await
            .unwrap()
            .unwrap()
            .state,
        RequestState::Pending
    );
    assert_eq!(
        wi.list_events(lead_room)
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == WorkEventKind::AssigneeChanged)
            .count(),
        events_before
    );

    // 4. Empty required_children updates children_done and re-evaluates parent DoD.
    let (reset_parent, reset_parent_room) = tasks
        .create_with_thread(new_task("Reset children_done"), Who::Assistant, at(16))
        .await
        .unwrap();
    let reset_parent_room = reset_parent_room.unwrap().id;
    let cd_check = wi
        .add_check(
            NewWorkCheck {
                thread_id: reset_parent_room,
                kind: CheckKind::ChildrenDone,
                label: "Children finished".to_owned(),
                target_ref: None,
                required: true,
            },
            at(16),
        )
        .await
        .unwrap();
    wi.add_check(
        NewWorkCheck {
            thread_id: reset_parent_room,
            kind: CheckKind::OwnerAccepted,
            label: "Owner sign-off".to_owned(),
            target_ref: None,
            required: true,
        },
        at(16),
    )
    .await
    .unwrap();
    let (_, c1) = make_child(&db, reset_parent.id, "Req child 1").await;
    wi.transition_stage(
        TransitionStageInput {
            thread_id: c1,
            to: WorkStatus::Done,
            actor: owner.clone(),
            reason: None,
            manual_close: true,
            idempotency_key: None,
        },
        at(17),
    )
    .await
    .unwrap();
    assert_eq!(
        wi.list_checks(reset_parent_room)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.id == cd_check.id)
            .unwrap()
            .status,
        CheckStatus::Passed
    );
    wi.set_child_required(c1, false, at(18)).await.unwrap();
    assert_eq!(
        wi.list_checks(reset_parent_room)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.id == cd_check.id)
            .unwrap()
            .status,
        CheckStatus::Pending
    );

    let (close_parent, close_parent_room) = tasks
        .create_with_thread(
            new_task("Auto-close after optional child"),
            Who::Assistant,
            at(19),
        )
        .await
        .unwrap();
    let close_parent_room = close_parent_room.unwrap().id;
    let (_, c2) = make_child(&db, close_parent.id, "Open child 2").await;
    wi.owner_accept(
        OwnerAcceptInput {
            thread_id: close_parent_room,
            actor: owner,
            note: Some("Accepted".to_owned()),
        },
        at(20),
    )
    .await
    .unwrap();
    assert_eq!(
        wi.get(close_parent_room).await.unwrap().unwrap().stage,
        WorkStatus::Todo
    );
    wi.set_child_required(c2, false, at(21)).await.unwrap();
    let parent_after_optional = wi.get(close_parent_room).await.unwrap().unwrap();
    assert_eq!(parent_after_optional.stage, WorkStatus::Done);
    assert_eq!(
        parent_after_optional.closure_kind,
        Some(ClosureKind::Verified)
    );
}

#[tokio::test]
async fn record_evidence_locks_shipped_revert_handles_pending_ci_and_tracks_bindings() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let tasks = db.tasks();
    let owner = WorkActor::human_owner("owner-1");

    let (parent, parent_room) = tasks
        .create_with_thread(new_task("Parent PR rollup"), Who::Assistant, at(1))
        .await
        .unwrap();
    let parent_room = parent_room.unwrap().id;
    let (child_task, child_room) = make_child(&db, parent.id, "Child PR").await;
    assert_eq!(
        wi.find_thread_by_task_id(child_task.get()).await.unwrap(),
        Some(child_room)
    );

    // Mixed-case repo canonicalizes in link_pr_binding.
    let binding = wi
        .link_pr_binding(
            LinkPrBindingInput {
                thread_id: child_room,
                repo: "Acme/App".to_owned(),
                number: 12,
                external_uri: None,
                actor: owner.clone(),
            },
            at(2),
        )
        .await
        .unwrap();
    assert_eq!(
        binding.pr_merged_check.target_ref.as_deref(),
        Some("github:acme/app#12")
    );
    assert_eq!(
        wi.find_threads_by_external_id("github:ACME/app#12")
            .await
            .unwrap(),
        vec![child_room]
    );
    assert_eq!(
        wi.list_active_pr_bindings("ACME/App").await.unwrap().len(),
        1
    );

    // Check-only binding (no PR evidence row) also appears in list_active_pr_bindings.
    let check_only_room = make_issue(&db, "Check-only binding").await;
    wi.add_check(
        NewWorkCheck {
            thread_id: check_only_room,
            kind: CheckKind::PrMerged,
            label: "PR #13 merged".to_owned(),
            target_ref: Some("github:Acme/App#13".to_owned()),
            required: true,
        },
        at(2),
    )
    .await
    .unwrap();
    let active_for_repo = wi.list_active_pr_bindings("acme/app").await.unwrap();
    assert!(
        active_for_repo
            .iter()
            .any(|b| b.thread_id == check_only_room && b.pr_number == 13)
    );

    // Green CI on sha-1 passes; same-SHA Pending re-run resets back to Pending; Waived stays Waived.
    let waived = wi
        .add_check(
            NewWorkCheck {
                thread_id: child_room,
                kind: CheckKind::CiGreen,
                label: "Waived CI".to_owned(),
                target_ref: None,
                required: false,
            },
            at(2),
        )
        .await
        .unwrap();
    wi.update_check(
        waived.id,
        UpdateWorkCheck {
            status: Some(CheckStatus::Waived),
            required: None,
            evidence_id: None,
            waive_reason: Some("ignored".to_owned()),
        },
        &owner,
        at(2),
    )
    .await
    .unwrap();
    let sha1 = "1111111111111111111111111111111111111111";
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: child_room,
            kind: EvidenceKind::CiSuite,
            external_uri: "https://github.com/acme/app/pull/12/checks".to_owned(),
            external_id: Some("github:acme/app#12".to_owned()),
            commit_sha: Some(sha1.to_owned()),
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "github".to_owned(),
            payload_json: json!({
                "headSha": sha1,
                "passedCount": 3,
                "failedCount": 0,
                "pendingCount": 0,
                "totalCount": 3
            }),
            observed_at: at(3),
            idempotency_key: Some("ci-1".to_owned()),
            auto_advance: true,
        },
        at(3),
    )
    .await
    .unwrap();
    // Same-SHA Open PR update must NOT clobber CI already evaluated on sha1.
    let same_sha_pr = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: child_room,
                kind: EvidenceKind::Pr,
                external_uri: binding.evidence.external_uri.clone(),
                external_id: Some("github:acme/app#12".to_owned()),
                commit_sha: Some(sha1.to_owned()),
                state: EvidenceState::Open,
                trust_level: EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "github".to_owned(),
                payload_json: json!({
                    "repo": "acme/app",
                    "number": 12,
                    "headSha": sha1,
                    "mergeState": MergeState::Approved.as_str()
                }),
                observed_at: at(4),
                idempotency_key: Some("pr-open-same-sha".to_owned()),
                auto_advance: true,
            },
            at(4),
        )
        .await
        .unwrap();
    assert!(!same_sha_pr.ci_reset_on_sha_advance);
    assert_eq!(
        wi.list_checks(child_room)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.id == binding.ci_green_check.id)
            .unwrap()
            .status,
        CheckStatus::Passed
    );

    // Same-SHA Pending re-run resets ci_green back to Pending without touching Waived.
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: child_room,
            kind: EvidenceKind::CiSuite,
            external_uri: "https://github.com/acme/app/pull/12/checks".to_owned(),
            external_id: Some("github:acme/app#12".to_owned()),
            commit_sha: Some(sha1.to_owned()),
            state: EvidenceState::Pending,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "github".to_owned(),
            payload_json: json!({
                "headSha": sha1,
                "passedCount": 1,
                "failedCount": 0,
                "pendingCount": 2,
                "totalCount": 3
            }),
            observed_at: at(5),
            idempotency_key: Some("ci-rerun-pending".to_owned()),
            auto_advance: true,
        },
        at(5),
    )
    .await
    .unwrap();
    let checks = wi.list_checks(child_room).await.unwrap();
    assert_eq!(
        checks
            .iter()
            .find(|c| c.id == binding.ci_green_check.id)
            .unwrap()
            .status,
        CheckStatus::Pending
    );
    assert_eq!(
        checks.iter().find(|c| c.id == waived.id).unwrap().status,
        CheckStatus::Waived
    );

    // Pass CI + merge PR -> reconciles parent and returns parent in reconciled_parents.
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: child_room,
            kind: EvidenceKind::CiSuite,
            external_uri: "https://github.com/acme/app/pull/12/checks".to_owned(),
            external_id: Some("github:acme/app#12".to_owned()),
            commit_sha: Some(sha1.to_owned()),
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "github".to_owned(),
            payload_json: json!({
                "headSha": sha1,
                "passedCount": 3,
                "failedCount": 0,
                "pendingCount": 0,
                "totalCount": 3
            }),
            observed_at: at(6),
            idempotency_key: Some("ci-pass-2".to_owned()),
            auto_advance: true,
        },
        at(6),
    )
    .await
    .unwrap();
    let merge_sha = "ABCDEF0123456789ABCDEF0123456789ABCDEF01";
    let merged = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: child_room,
                kind: EvidenceKind::Pr,
                external_uri: binding.evidence.external_uri.clone(),
                external_id: Some("github:acme/app#12".to_owned()),
                commit_sha: Some(merge_sha.to_owned()),
                state: EvidenceState::Merged,
                trust_level: EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "github".to_owned(),
                payload_json: json!({
                    "repo": "acme/app",
                    "number": 12,
                    "headSha": sha1,
                    "mergeCommitSha": merge_sha,
                    "mergeState": MergeState::Merged.as_str()
                }),
                observed_at: at(7),
                idempotency_key: Some("pr-merged-12".to_owned()),
                auto_advance: true,
            },
            at(7),
        )
        .await
        .unwrap();
    assert_eq!(merged.transitioned_to, Some(WorkStatus::Done));
    assert_eq!(merged.reconciled_parents, vec![parent_room]);
    assert_eq!(
        wi.find_threads_by_commit_sha(&merge_sha.to_ascii_lowercase())
            .await
            .unwrap(),
        vec![child_room]
    );

    // Shipped Done refuses PR revert evidence BEFORE mutating evidence or checks.
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: child_room,
            kind: EvidenceKind::InBuild,
            external_uri: "build://mac/200".to_owned(),
            external_id: None,
            commit_sha: Some(merge_sha.to_owned()),
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "ci_release".to_owned(),
            payload_json: json!({
                "platform": "mac",
                "buildNumber": "200",
                "commitSha": merge_sha
            }),
            observed_at: at(8),
            idempotency_key: Some("in-build-200".to_owned()),
            auto_advance: true,
        },
        at(8),
    )
    .await
    .unwrap();
    let refused = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: child_room,
                kind: EvidenceKind::Pr,
                external_uri: binding.evidence.external_uri.clone(),
                external_id: Some("github:acme/app#12".to_owned()),
                commit_sha: Some(merge_sha.to_owned()),
                state: EvidenceState::Reverted,
                trust_level: EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "github".to_owned(),
                payload_json: json!({
                    "repo": "acme/app",
                    "number": 12,
                    "mergeCommitSha": merge_sha,
                    "mergeState": MergeState::Reverted.as_str()
                }),
                observed_at: at(9),
                idempotency_key: Some("pr-revert-too-late".to_owned()),
                auto_advance: true,
            },
            at(9),
        )
        .await;
    assert!(matches!(
        refused,
        Err(WorkItemStoreError::Refused(
            WorkRefusal::CannotRevertShippedItem
        ))
    ));
    let pr_after = wi
        .list_evidence(child_room)
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.kind == EvidenceKind::Pr)
        .unwrap();
    assert_eq!(pr_after.state, EvidenceState::Merged);
    assert_eq!(
        wi.list_checks(child_room)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.id == binding.pr_merged_check.id)
            .unwrap()
            .status,
        CheckStatus::Passed
    );
}

#[tokio::test]
async fn force_merged_pr_on_new_head_sha_resets_stale_ci_green() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let owner = WorkActor::human_owner("owner-1");
    let room = make_issue(&db, "Force merge guard").await;

    let binding = wi
        .link_pr_binding(
            LinkPrBindingInput {
                thread_id: room,
                repo: "acme/app".to_owned(),
                number: 19,
                external_uri: None,
                actor: owner.clone(),
            },
            at(1),
        )
        .await
        .unwrap();
    let sha1 = "1111111111111111111111111111111111111111";
    let sha2 = "2222222222222222222222222222222222222222";
    let merge_sha = "3333333333333333333333333333333333333333";

    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: room,
            kind: EvidenceKind::CiSuite,
            external_uri: "https://github.com/acme/app/pull/19/checks".to_owned(),
            external_id: Some("github:acme/app#19".to_owned()),
            commit_sha: Some(sha1.to_owned()),
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "github".to_owned(),
            payload_json: json!({
                "headSha": sha1,
                "passedCount": 4,
                "failedCount": 0,
                "pendingCount": 0,
                "totalCount": 4
            }),
            observed_at: at(2),
            idempotency_key: Some("fm-ci-sha1".to_owned()),
            auto_advance: true,
        },
        at(2),
    )
    .await
    .unwrap();

    let merged = wi
        .record_evidence(
            RecordEvidenceInput {
                thread_id: room,
                kind: EvidenceKind::Pr,
                external_uri: binding.evidence.external_uri,
                external_id: Some("github:acme/app#19".to_owned()),
                commit_sha: Some(merge_sha.to_owned()),
                state: EvidenceState::Merged,
                trust_level: EvidenceTrustLevel::VerifiedExternal,
                source_plugin: "github".to_owned(),
                payload_json: json!({
                    "repo": "acme/app",
                    "number": 19,
                    "headSha": sha2,
                    "mergeCommitSha": merge_sha,
                    "mergeState": MergeState::Merged.as_str()
                }),
                observed_at: at(3),
                idempotency_key: Some("fm-pr-merged-sha2".to_owned()),
                auto_advance: true,
            },
            at(3),
        )
        .await
        .unwrap();
    assert!(merged.ci_reset_on_sha_advance);
    let checks = wi.list_checks(room).await.unwrap();
    assert_eq!(
        checks
            .iter()
            .find(|c| c.id == binding.ci_green_check.id)
            .unwrap()
            .status,
        CheckStatus::Pending
    );
    assert_eq!(
        checks
            .iter()
            .find(|c| c.id == binding.pr_merged_check.id)
            .unwrap()
            .status,
        CheckStatus::Passed
    );
    assert_eq!(
        wi.get(room).await.unwrap().unwrap().stage,
        WorkStatus::InReview
    );
}
