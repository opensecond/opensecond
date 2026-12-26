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
use opensecond_core::delegation::DelegationState;
use opensecond_core::task::{Owner, Status, TaskChange, ThreadAssignee, Who};
use opensecond_core::work_item::{
    ActorKind, AssignmentRole, CheckKind, CheckStatus, ClosureKind, EvidenceKind, EvidenceState,
    EvidenceTrustLevel, MergeState, PrincipalKind, RelationKind, WorkActor, WorkEventKind,
    WorkKind, WorkRefusal, WorkStatus,
};
use opensecond_db::{
    AddRelationInput, CreateDelegationBatch, Database, LinkPrBindingInput, NewDelegationChild,
    NewTask, NewWorkCheck, OwnerAcceptInput, RecordEvidenceInput, ResolveDoneInput,
    ResolveDoneOutcome, RevertBeforeShipInput, TransitionStageInput, UpdateWorkCheck,
    UpsertAssignmentInput, WorkItemBoardQuery, WorkItemStoreError,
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
