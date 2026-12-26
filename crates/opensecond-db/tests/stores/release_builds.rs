// License: PolyForm-Noncommercial-1.0.0

//! Integration tests for [`ReleaseBuildStore`], commit-to-build provenance linking, parent build
//! propagation, out-of-order attachment, `build_tracking_enabled` gating, and pre-ship revert
//! locking under `PRAGMA foreign_keys = ON`.
#![expect(
    clippy::unwrap_used,
    reason = "integration tests unwrap setup and assertions directly"
)]
#![expect(
    clippy::too_many_lines,
    reason = "end-to-end provenance tests walk full multi-step release lifecycles"
)]

use std::collections::BTreeSet;

use opensecond_core::SpaceId;
use opensecond_core::task::{Owner, Who};
use opensecond_core::work_item::{
    ActorKind, CheckKind, EvidenceKind, EvidenceState, EvidenceTrustLevel, MergeState, WorkActor,
    WorkEventKind, WorkRefusal, WorkStatus,
};
use opensecond_db::{
    Database, LinkPrBindingInput, NewSpace, NewTask, RecordBuildProvenanceInput,
    RecordEvidenceInput, ReleaseBuildPlatform, ReleaseBuildStoreError, RevertBeforeShipInput,
    TransitionStageInput, WorkItemStoreError,
};
use serde_json::json;

use super::common::{at, database};

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SHA_C: &str = "cccccccccccccccccccccccccccccccccccccccc";
const SHA_D: &str = "dddddddddddddddddddddddddddddddddddddddd";

async fn make_issue(
    db: &Database,
    title: &str,
) -> (opensecond_core::task::TaskId, opensecond_core::RoomId) {
    let (task, room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: title.to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
            at(1),
        )
        .await
        .unwrap();
    (task.id, room.unwrap().id)
}

async fn make_child(
    db: &Database,
    parent_task_id: opensecond_core::task::TaskId,
    title: &str,
) -> opensecond_core::RoomId {
    let (_, room) = db
        .tasks()
        .create_with_thread(
            NewTask {
                title: title.to_owned(),
                owner: Some(Owner::Assistant),
                parent: Some(parent_task_id),
                ..NewTask::default()
            },
            Who::Assistant,
            at(2),
        )
        .await
        .unwrap();
    room.unwrap().id
}

async fn link_and_merge_pr(
    db: &Database,
    thread_id: opensecond_core::RoomId,
    repo: &str,
    pr_number: u64,
    merge_sha: &str,
    secs: i64,
) {
    let wi = db.work_items();
    let binding = wi
        .link_pr_binding(
            LinkPrBindingInput {
                thread_id,
                repo: repo.to_owned(),
                number: pr_number,
                external_uri: None,
                actor: WorkActor::human_owner("owner"),
            },
            at(secs),
        )
        .await
        .unwrap();
    Box::pin(wi.record_evidence(
        RecordEvidenceInput {
            thread_id,
            kind: EvidenceKind::CiSuite,
            external_uri: format!("https://github.com/{repo}/pull/{pr_number}/checks"),
            external_id: Some(format!("github:{repo}#{pr_number}")),
            commit_sha: Some(merge_sha.to_owned()),
            state: EvidenceState::Passed,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "jisr".to_owned(),
            payload_json: json!({
                "repo": repo,
                "headSha": merge_sha,
                "passedCount": 5,
                "failedCount": 0,
                "pendingCount": 0,
                "totalCount": 5
            }),
            observed_at: at(secs + 1),
            idempotency_key: Some(format!("ci:{repo}#{pr_number}:{secs}")),
            auto_advance: true,
        },
        at(secs + 1),
    ))
    .await
    .unwrap();
    Box::pin(wi.record_evidence(
        RecordEvidenceInput {
            thread_id,
            kind: EvidenceKind::Pr,
            external_uri: binding.evidence.external_uri,
            external_id: Some(format!("github:{repo}#{pr_number}")),
            commit_sha: Some(merge_sha.to_owned()),
            state: EvidenceState::Merged,
            trust_level: EvidenceTrustLevel::VerifiedExternal,
            source_plugin: "jisr".to_owned(),
            payload_json: json!({
                "repo": repo,
                "number": pr_number,
                "headSha": merge_sha,
                "mergeCommitSha": merge_sha,
                "mergeState": MergeState::Merged.as_str()
            }),
            observed_at: at(secs + 2),
            idempotency_key: Some(format!("pr:{repo}#{pr_number}:{secs}")),
            auto_advance: true,
        },
        at(secs + 2),
    ))
    .await
    .unwrap();
}

#[tokio::test]
async fn joins_merged_pr_idempotently_detects_conflict_and_locks_pre_ship_revert() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let rb = db.release_builds();

    let (_, room) = make_issue(&db, "Push alerts fix").await;
    link_and_merge_pr(&db, room, "Acme/App", 212, SHA_A, 10).await;

    let before = wi.get_snapshot(room, false).await.unwrap().unwrap();
    assert_eq!(before.item.stage, WorkStatus::Done);
    let first_done = before.item.first_done_at.unwrap();
    assert!(!before.build_tracking_enabled);
    assert_eq!(before.flags.build_label, None);
    assert_eq!(before.flags.shipped_label, None);

    // Record a sibling build in the same repo first -> enables buildTrackingEnabled with "Not in a build yet".
    let sibling = rb
        .record_provenance(
            RecordBuildProvenanceInput {
                platform: ReleaseBuildPlatform::Ios,
                repo: "acme/app".to_owned(),
                build_number: "10033".to_owned(),
                version: Some("1.9.0".to_owned()),
                commit_sha: SHA_D.to_owned(),
                parent_commit_sha: None,
                commit_shas: vec![],
                release_tag: Some("v1.9.0-ios".to_owned()),
                published_at: at(20),
                source: "ci_release".to_owned(),
                actor_kind: ActorKind::System,
                allowed_spaces: None,
            },
            at(20),
        )
        .await
        .unwrap();
    assert!(sibling.created);
    assert_eq!(sibling.matched_thread_ids, []);
    assert!(sibling.affected_thread_ids.contains(&room));

    let tracked = wi.get_snapshot(room, false).await.unwrap().unwrap();
    assert!(tracked.build_tracking_enabled);
    assert_eq!(
        tracked.flags.build_label.as_deref(),
        Some("Not in a build yet")
    );
    assert_eq!(tracked.flags.shipped_label, None);
    assert!(!tracked.flags.is_shipped);

    // Record build containing SHA_A (uppercase input verifies normalization).
    let outcome = rb
        .record_provenance(
            RecordBuildProvenanceInput {
                platform: ReleaseBuildPlatform::Ios,
                repo: "ACME/APP".to_owned(),
                build_number: "10034".to_owned(),
                version: Some("1.9.1".to_owned()),
                commit_sha: SHA_B.to_owned(),
                parent_commit_sha: Some(SHA_D.to_owned()),
                commit_shas: vec![SHA_A.to_ascii_uppercase()],
                release_tag: Some("v1.9.1-ios".to_owned()),
                published_at: at(30),
                source: "ci_release".to_owned(),
                actor_kind: ActorKind::System,
                allowed_spaces: None,
            },
            at(30),
        )
        .await
        .unwrap();
    assert!(outcome.created);
    assert_eq!(outcome.matched_thread_ids, vec![room]);
    assert_eq!(outcome.linked_evidence_count, 1);

    let after = wi.get_snapshot(room, false).await.unwrap().unwrap();
    assert_eq!(after.item.stage, WorkStatus::Done);
    assert_eq!(after.item.first_done_at, Some(first_done));
    assert!(after.build_tracking_enabled);
    assert!(after.flags.is_shipped);
    assert_eq!(after.flags.build_label.as_deref(), Some("In build 10034"));
    assert_eq!(after.flags.shipped_label.as_deref(), Some("In build 10034"));

    // Idempotent replay produces zero duplicate rows or events.
    let replay = rb
        .record_provenance(
            RecordBuildProvenanceInput {
                platform: ReleaseBuildPlatform::Ios,
                repo: "acme/app".to_owned(),
                build_number: "10034".to_owned(),
                version: Some("1.9.1".to_owned()),
                commit_sha: SHA_B.to_owned(),
                parent_commit_sha: None,
                commit_shas: vec![SHA_A.to_owned()],
                release_tag: Some("v1.9.1-ios".to_owned()),
                published_at: at(35),
                source: "ci_release".to_owned(),
                actor_kind: ActorKind::System,
                allowed_spaces: None,
            },
            at(35),
        )
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(replay.linked_evidence_count, 0);
    let in_build_ev = wi
        .list_evidence(room)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == EvidenceKind::InBuild)
        .count();
    assert_eq!(in_build_ev, 1);
    let build_events = wi
        .list_events(room)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| {
            e.kind == WorkEventKind::EvidenceRecorded
                && e.reason.as_deref() == Some("Included in build 10034")
        })
        .count();
    assert_eq!(build_events, 1);

    // Mismatched commit_sha for existing (platform, repo, build_number) returns Conflict.
    let err = rb
        .record_provenance(
            RecordBuildProvenanceInput {
                platform: ReleaseBuildPlatform::Ios,
                repo: "acme/app".to_owned(),
                build_number: "10034".to_owned(),
                version: None,
                commit_sha: SHA_C.to_owned(),
                parent_commit_sha: None,
                commit_shas: vec![],
                release_tag: None,
                published_at: at(40),
                source: "ci_release".to_owned(),
                actor_kind: ActorKind::System,
                allowed_spaces: None,
            },
            at(40),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, ReleaseBuildStoreError::Conflict(_)));

    // Pre-ship revert is refused once verified in_build evidence exists.
    let revert_err = wi
        .revert_before_ship(
            RevertBeforeShipInput {
                thread_id: room,
                reason: Some("reverted after release".to_owned()),
                reverted_pr_uri: None,
                actor: WorkActor::human_owner("owner"),
                idempotency_key: None,
            },
            at(45),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        revert_err,
        WorkItemStoreError::Refused(WorkRefusal::CannotRevertShippedItem)
    ));
}

#[tokio::test]
async fn ignores_wrong_repo_unverified_and_reverted_and_bumps_latest_builds_monotonically() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let rb = db.release_builds();

    let (_, wrong_repo) = make_issue(&db, "Wrong repo").await;
    link_and_merge_pr(&db, wrong_repo, "other/repo", 1, SHA_A, 10).await;

    let (_, unverified) = make_issue(&db, "Unverified claim").await;
    wi.record_evidence(
        RecordEvidenceInput {
            thread_id: unverified,
            kind: EvidenceKind::Pr,
            external_uri: "https://github.com/acme/app/pull/5".to_owned(),
            external_id: Some("github:acme/app#5".to_owned()),
            commit_sha: Some(SHA_A.to_owned()),
            state: EvidenceState::Merged,
            trust_level: EvidenceTrustLevel::UnverifiedClaim,
            source_plugin: "agent".to_owned(),
            payload_json: json!({ "repo": "acme/app", "number": 5, "mergeState": "merged" }),
            observed_at: at(12),
            idempotency_key: None,
            auto_advance: true,
        },
        at(12),
    )
    .await
    .unwrap();

    let (_, reverted) = make_issue(&db, "Reverted PR").await;
    link_and_merge_pr(&db, reverted, "acme/app", 6, SHA_A, 15).await;
    wi.revert_before_ship(
        RevertBeforeShipInput {
            thread_id: reverted,
            reason: Some("bad deploy".to_owned()),
            reverted_pr_uri: Some("https://github.com/acme/app/pull/6".to_owned()),
            actor: WorkActor::human_owner("owner"),
            idempotency_key: None,
        },
        at(20),
    )
    .await
    .unwrap();

    let out = rb
        .record_provenance(
            RecordBuildProvenanceInput {
                platform: ReleaseBuildPlatform::Ios,
                repo: "acme/app".to_owned(),
                build_number: "200".to_owned(),
                version: None,
                commit_sha: SHA_A.to_owned(),
                parent_commit_sha: None,
                commit_shas: vec![],
                release_tag: None,
                published_at: at(25),
                source: "ci_release".to_owned(),
                actor_kind: ActorKind::System,
                allowed_spaces: None,
            },
            at(25),
        )
        .await
        .unwrap();
    assert_eq!(out.matched_thread_ids, []);
    assert_eq!(db.builds().latest().await.unwrap().ios, Some(200));

    // Lower numeric build, non-numeric build string, and server platform do not overwrite ios=200.
    for (platform, number, sha) in [
        (ReleaseBuildPlatform::Ios, "150", SHA_B),
        (ReleaseBuildPlatform::Ios, "nightly-abc", SHA_C),
        (ReleaseBuildPlatform::Server, "9999", SHA_D),
    ] {
        rb.record_provenance(
            RecordBuildProvenanceInput {
                platform,
                repo: "acme/app".to_owned(),
                build_number: number.to_owned(),
                version: None,
                commit_sha: sha.to_owned(),
                parent_commit_sha: None,
                commit_shas: vec![],
                release_tag: None,
                published_at: at(30),
                source: "ci_release".to_owned(),
                actor_kind: ActorKind::System,
                allowed_spaces: None,
            },
            at(30),
        )
        .await
        .unwrap();
    }
    let latest = db.builds().latest().await.unwrap();
    assert_eq!(latest.ios, Some(200));
    assert_eq!(latest.mac, None);

    // Non-code issue stays buildTrackingEnabled=false even after acme/app has builds.
    let (_, non_code) = make_issue(&db, "Write launch post").await;
    let nc_snap = wi.get_snapshot(non_code, false).await.unwrap().unwrap();
    assert!(!nc_snap.build_tracking_enabled);
    assert_eq!(nc_snap.flags.build_label, None);
}

#[tokio::test]
async fn propagates_parent_build_only_when_done_and_all_code_children_ship() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let rb = db.release_builds();

    // Case 1: 2 code children — parent only gets in_build after BOTH ship.
    let (p1_task, p1_room) = make_issue(&db, "Two-PR feature").await;
    let c1 = make_child(&db, p1_task, "API part").await;
    let c2 = make_child(&db, p1_task, "Client part").await;
    link_and_merge_pr(&db, c1, "acme/app", 10, SHA_A, 10).await;
    link_and_merge_pr(&db, c2, "acme/app", 11, SHA_B, 15).await;
    assert_eq!(
        wi.get(p1_room).await.unwrap().unwrap().stage,
        WorkStatus::Done
    );

    rb.record_provenance(
        RecordBuildProvenanceInput {
            platform: ReleaseBuildPlatform::Mac,
            repo: "acme/app".to_owned(),
            build_number: "501".to_owned(),
            version: None,
            commit_sha: SHA_A.to_owned(),
            parent_commit_sha: None,
            commit_shas: vec![],
            release_tag: None,
            published_at: at(20),
            source: "ci_release".to_owned(),
            actor_kind: ActorKind::System,
            allowed_spaces: None,
        },
        at(20),
    )
    .await
    .unwrap();
    let p1_mid = wi.get_snapshot(p1_room, false).await.unwrap().unwrap();
    assert!(!p1_mid.flags.is_shipped);
    assert_eq!(
        p1_mid.flags.build_label.as_deref(),
        Some("Not in a build yet")
    );

    rb.record_provenance(
        RecordBuildProvenanceInput {
            platform: ReleaseBuildPlatform::Mac,
            repo: "acme/app".to_owned(),
            build_number: "502".to_owned(),
            version: None,
            commit_sha: SHA_B.to_owned(),
            parent_commit_sha: None,
            commit_shas: vec![],
            release_tag: None,
            published_at: at(30),
            source: "ci_release".to_owned(),
            actor_kind: ActorKind::System,
            allowed_spaces: None,
        },
        at(30),
    )
    .await
    .unwrap();
    let p1_done = wi.get_snapshot(p1_room, false).await.unwrap().unwrap();
    assert!(p1_done.flags.is_shipped);
    assert_eq!(p1_done.flags.shipped_label.as_deref(), Some("In build 502"));

    // Case 2: Mixed code + manual child — code child ships while manual child is still open.
    // Parent must NOT claim in_build until manual child completes and parent transitions to Done.
    let (p2_task, p2_room) = make_issue(&db, "Mixed feature").await;
    let code_child = make_child(&db, p2_task, "Ship code").await;
    let manual_child = make_child(&db, p2_task, "QA pass").await;
    link_and_merge_pr(&db, code_child, "acme/app", 12, SHA_C, 40).await;
    wi.add_check(
        opensecond_db::NewWorkCheck {
            thread_id: manual_child,
            kind: CheckKind::Custom,
            label: "Manual QA".to_owned(),
            target_ref: None,
            required: true,
        },
        at(41),
    )
    .await
    .unwrap();

    rb.record_provenance(
        RecordBuildProvenanceInput {
            platform: ReleaseBuildPlatform::Mac,
            repo: "acme/app".to_owned(),
            build_number: "503".to_owned(),
            version: None,
            commit_sha: SHA_C.to_owned(),
            parent_commit_sha: None,
            commit_shas: vec![],
            release_tag: None,
            published_at: at(45),
            source: "ci_release".to_owned(),
            actor_kind: ActorKind::System,
            allowed_spaces: None,
        },
        at(45),
    )
    .await
    .unwrap();
    let p2_open = wi.get_snapshot(p2_room, false).await.unwrap().unwrap();
    assert_ne!(p2_open.item.stage, WorkStatus::Done);
    assert!(!p2_open.flags.is_shipped);

    let checks = wi.list_checks(manual_child).await.unwrap();
    wi.update_check(
        checks[0].id,
        opensecond_db::UpdateWorkCheck {
            status: Some(opensecond_core::work_item::CheckStatus::Waived),
            required: None,
            waive_reason: Some("Passed on device".to_owned()),
            evidence_id: None,
        },
        &WorkActor::human_owner("owner"),
        at(50),
    )
    .await
    .unwrap();
    let p2_done = wi.get_snapshot(p2_room, false).await.unwrap().unwrap();
    assert_eq!(p2_done.item.stage, WorkStatus::Done);
    assert!(p2_done.flags.is_shipped);
    assert_eq!(p2_done.flags.shipped_label.as_deref(), Some("In build 503"));

    // Case 3: Out-of-order arrival — build recorded BEFORE merged PR evidence arrives.
    let (_, ooo_room) = make_issue(&db, "Out of order").await;
    rb.record_provenance(
        RecordBuildProvenanceInput {
            platform: ReleaseBuildPlatform::Mac,
            repo: "acme/app".to_owned(),
            build_number: "504".to_owned(),
            version: None,
            commit_sha: SHA_D.to_owned(),
            parent_commit_sha: None,
            commit_shas: vec![],
            release_tag: None,
            published_at: at(60),
            source: "ci_release".to_owned(),
            actor_kind: ActorKind::System,
            allowed_spaces: None,
        },
        at(60),
    )
    .await
    .unwrap();
    link_and_merge_pr(&db, ooo_room, "acme/app", 13, SHA_D, 65).await;
    let ooo_snap = wi.get_snapshot(ooo_room, false).await.unwrap().unwrap();
    assert_eq!(ooo_snap.item.stage, WorkStatus::Done);
    assert!(ooo_snap.flags.is_shipped);
    assert_eq!(
        ooo_snap.flags.shipped_label.as_deref(),
        Some("In build 504")
    );

    // Verify Space allowlist containment filters out-of-space threads.
    let other_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Other".to_owned(),
                ..NewSpace::default()
            },
            at(70),
        )
        .await
        .unwrap();
    let (_, sp_b_room) = make_issue(&db, "Space B").await;
    let mut allowed = BTreeSet::new();
    allowed.insert(SpaceId::new(other_space.id.get()));
    let scoped_res = rb
        .record_provenance(
            RecordBuildProvenanceInput {
                platform: ReleaseBuildPlatform::Mac,
                repo: "acme/app".to_owned(),
                build_number: "505".to_owned(),
                version: None,
                commit_sha: SHA_D.to_owned(),
                parent_commit_sha: None,
                commit_shas: vec![],
                release_tag: None,
                published_at: at(75),
                source: "github_release:jisr".to_owned(),
                actor_kind: ActorKind::Plugin,
                allowed_spaces: Some(allowed),
            },
            at(75),
        )
        .await
        .unwrap();
    assert_eq!(scoped_res.matched_thread_ids, []);
    let _ = sp_b_room;

    // Revert-before-ship check before build succeeds.
    let (_, pre_ship_room) = make_issue(&db, "Pre-ship revert ok").await;
    link_and_merge_pr(
        &db,
        pre_ship_room,
        "acme/app",
        14,
        "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
        80,
    )
    .await;
    wi.transition_stage(
        TransitionStageInput {
            thread_id: pre_ship_room,
            to: WorkStatus::InReview,
            manual_close: false,
            reason: Some("Revert before ship".to_owned()),
            actor: WorkActor::human_owner("owner"),
            idempotency_key: None,
        },
        at(85),
    )
    .await
    .unwrap();
    assert_eq!(
        wi.get(pre_ship_room).await.unwrap().unwrap().stage,
        WorkStatus::InReview
    );
}

#[tokio::test]
async fn latest_release_tag_isolates_platforms_in_monorepo() {
    let (_dir, db) = database().await;
    let rb = db.release_builds();

    for (platform, number, tag, sha, secs) in [
        (ReleaseBuildPlatform::Ios, "10033", "v1.9.0-ios", SHA_A, 10),
        (ReleaseBuildPlatform::Mac, "500", "v2.0.0-mac", SHA_B, 20),
        (
            ReleaseBuildPlatform::Server,
            "900",
            "v3.0.0-server",
            SHA_C,
            30,
        ),
    ] {
        rb.record_provenance(
            RecordBuildProvenanceInput {
                platform,
                repo: "acme/app".to_owned(),
                build_number: number.to_owned(),
                version: None,
                commit_sha: sha.to_owned(),
                parent_commit_sha: None,
                commit_shas: vec![],
                release_tag: Some(tag.to_owned()),
                published_at: at(secs),
                source: "ci_release".to_owned(),
                actor_kind: ActorKind::System,
                allowed_spaces: None,
            },
            at(secs),
        )
        .await
        .unwrap();
    }

    assert_eq!(
        rb.latest_release_tag_for_repo(ReleaseBuildPlatform::Ios, "Acme/App", "v1.9.1-ios")
            .await
            .unwrap()
            .as_deref(),
        Some("v1.9.0-ios")
    );
    assert_eq!(
        rb.latest_release_tag_for_repo(ReleaseBuildPlatform::Mac, "acme/app", "v2.0.1-mac")
            .await
            .unwrap()
            .as_deref(),
        Some("v2.0.0-mac")
    );
    assert_eq!(
        rb.latest_release_tag_for_repo(ReleaseBuildPlatform::Server, "acme/app", "v3.0.1-server")
            .await
            .unwrap()
            .as_deref(),
        Some("v3.0.0-server")
    );
    assert_eq!(
        rb.latest_release_tag_for_repo(ReleaseBuildPlatform::Ios, "acme/app", "v1.9.0-ios")
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn parent_build_propagation_handles_optional_children_and_resolve_done() {
    let (_dir, db) = database().await;
    let wi = db.work_items();
    let rb = db.release_builds();

    // 1. Optional unfinished code child does NOT block propagation.
    let (p1_task, p1_room) = make_issue(&db, "Optional unfinished").await;
    let c_req = make_child(&db, p1_task, "Required code").await;
    let c_opt = make_child(&db, p1_task, "Optional code").await;
    wi.set_child_required(c_opt, false, at(5)).await.unwrap();
    wi.link_pr_binding(
        LinkPrBindingInput {
            thread_id: c_opt,
            repo: "acme/app".to_owned(),
            number: 101,
            external_uri: None,
            actor: WorkActor::human_owner("owner"),
        },
        at(6),
    )
    .await
    .unwrap();
    link_and_merge_pr(&db, c_req, "acme/app", 100, SHA_A, 10).await;
    assert_eq!(
        wi.get(p1_room).await.unwrap().unwrap().stage,
        WorkStatus::Done
    );
    rb.record_provenance(
        RecordBuildProvenanceInput {
            platform: ReleaseBuildPlatform::Ios,
            repo: "acme/app".to_owned(),
            build_number: "601".to_owned(),
            version: None,
            commit_sha: SHA_A.to_owned(),
            parent_commit_sha: None,
            commit_shas: vec![],
            release_tag: None,
            published_at: at(20),
            source: "ci_release".to_owned(),
            actor_kind: ActorKind::System,
            allowed_spaces: None,
        },
        at(20),
    )
    .await
    .unwrap();
    let p1_snap = wi.get_snapshot(p1_room, false).await.unwrap().unwrap();
    assert!(p1_snap.flags.is_shipped);
    assert_eq!(p1_snap.flags.shipped_label.as_deref(), Some("In build 601"));

    // 2. Optional Done code child DOES participate and parent waits for its build.
    let (p2_task, p2_room) = make_issue(&db, "Optional done").await;
    let c_req2 = make_child(&db, p2_task, "Required code 2").await;
    let c_opt2 = make_child(&db, p2_task, "Optional code 2").await;
    wi.set_child_required(c_opt2, false, at(25)).await.unwrap();
    link_and_merge_pr(&db, c_req2, "acme/app", 102, SHA_B, 30).await;
    link_and_merge_pr(&db, c_opt2, "acme/app", 103, SHA_C, 35).await;
    assert_eq!(
        wi.get(p2_room).await.unwrap().unwrap().stage,
        WorkStatus::Done
    );
    rb.record_provenance(
        RecordBuildProvenanceInput {
            platform: ReleaseBuildPlatform::Ios,
            repo: "acme/app".to_owned(),
            build_number: "602".to_owned(),
            version: None,
            commit_sha: SHA_B.to_owned(),
            parent_commit_sha: None,
            commit_shas: vec![],
            release_tag: None,
            published_at: at(40),
            source: "ci_release".to_owned(),
            actor_kind: ActorKind::System,
            allowed_spaces: None,
        },
        at(40),
    )
    .await
    .unwrap();
    let p2_mid = wi.get_snapshot(p2_room, false).await.unwrap().unwrap();
    assert!(!p2_mid.flags.is_shipped);
    rb.record_provenance(
        RecordBuildProvenanceInput {
            platform: ReleaseBuildPlatform::Ios,
            repo: "acme/app".to_owned(),
            build_number: "603".to_owned(),
            version: None,
            commit_sha: SHA_C.to_owned(),
            parent_commit_sha: None,
            commit_shas: vec![],
            release_tag: None,
            published_at: at(45),
            source: "ci_release".to_owned(),
            actor_kind: ActorKind::System,
            allowed_spaces: None,
        },
        at(45),
    )
    .await
    .unwrap();
    let p2_shipped = wi.get_snapshot(p2_room, false).await.unwrap().unwrap();
    assert!(p2_shipped.flags.is_shipped);
    assert_eq!(
        p2_shipped.flags.shipped_label.as_deref(),
        Some("In build 603")
    );

    // 3a. Verified resolve_done propagates child build evidence.
    let (p3_task, p3_room) = make_issue(&db, "Verified resolve_done").await;
    let c_v = make_child(&db, p3_task, "Verified child").await;
    link_and_merge_pr(&db, c_v, "acme/app", 104, SHA_D, 50).await;
    assert_eq!(
        wi.get(p3_room).await.unwrap().unwrap().stage,
        WorkStatus::Done
    );
    wi.revert_before_ship(
        RevertBeforeShipInput {
            thread_id: p3_room,
            reason: Some("reopen before ship".to_owned()),
            reverted_pr_uri: None,
            actor: WorkActor::human_owner("owner"),
            idempotency_key: None,
        },
        at(55),
    )
    .await
    .unwrap();
    rb.record_provenance(
        RecordBuildProvenanceInput {
            platform: ReleaseBuildPlatform::Ios,
            repo: "acme/app".to_owned(),
            build_number: "604".to_owned(),
            version: None,
            commit_sha: SHA_D.to_owned(),
            parent_commit_sha: None,
            commit_shas: vec![],
            release_tag: None,
            published_at: at(60),
            source: "ci_release".to_owned(),
            actor_kind: ActorKind::System,
            allowed_spaces: None,
        },
        at(60),
    )
    .await
    .unwrap();
    let p3_mid = wi.get_snapshot(p3_room, false).await.unwrap().unwrap();
    assert_eq!(p3_mid.item.stage, WorkStatus::InReview);
    assert!(!p3_mid.flags.is_shipped);
    wi.resolve_done(
        opensecond_db::ResolveDoneInput {
            thread_id: p3_room,
            manual_close: false,
            reason: None,
            actor: WorkActor::human_owner("owner"),
            idempotency_key: None,
        },
        at(65),
    )
    .await
    .unwrap();
    let p3_done = wi.get_snapshot(p3_room, false).await.unwrap().unwrap();
    assert_eq!(p3_done.item.stage, WorkStatus::Done);
    assert!(p3_done.flags.is_shipped);
    assert_eq!(p3_done.flags.shipped_label.as_deref(), Some("In build 604"));

    // 3b. Manual resolve_done propagates shipped optional Done child build evidence.
    let sha_e = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    let (p4_task, p4_room) = make_issue(&db, "Manual resolve_done").await;
    let c_m = make_child(&db, p4_task, "Optional shipped child").await;
    wi.set_child_required(c_m, false, at(70)).await.unwrap();
    link_and_merge_pr(&db, c_m, "acme/app", 105, sha_e, 75).await;
    rb.record_provenance(
        RecordBuildProvenanceInput {
            platform: ReleaseBuildPlatform::Ios,
            repo: "acme/app".to_owned(),
            build_number: "605".to_owned(),
            version: None,
            commit_sha: sha_e.to_owned(),
            parent_commit_sha: None,
            commit_shas: vec![],
            release_tag: None,
            published_at: at(80),
            source: "ci_release".to_owned(),
            actor_kind: ActorKind::System,
            allowed_spaces: None,
        },
        at(80),
    )
    .await
    .unwrap();
    let p4_open = wi.get_snapshot(p4_room, false).await.unwrap().unwrap();
    assert_ne!(p4_open.item.stage, WorkStatus::Done);
    assert!(!p4_open.flags.is_shipped);
    wi.resolve_done(
        opensecond_db::ResolveDoneInput {
            thread_id: p4_room,
            manual_close: true,
            reason: Some("Shipped optional child".to_owned()),
            actor: WorkActor::human_owner("owner"),
            idempotency_key: None,
        },
        at(85),
    )
    .await
    .unwrap();
    let p4_done = wi.get_snapshot(p4_room, false).await.unwrap().unwrap();
    assert_eq!(p4_done.item.stage, WorkStatus::Done);
    assert!(p4_done.flags.is_shipped);
    assert_eq!(p4_done.flags.shipped_label.as_deref(), Some("In build 605"));
}
