// License: PolyForm-Noncommercial-1.0.0

//! Integration tests for [`ReleaseBuildStore`] (`release_builds`, `release_build_commits`,
//! idempotent replay, SHA conflict detection, input validation, `latest_builds` monotonic bump,
//! and commit-SHA lookup) under `PRAGMA foreign_keys = ON`.

use opensecond_core::work_item::ActorKind;
use opensecond_db::{
    RecordBuildProvenanceInput, ReleaseBuildPlatform, ReleaseBuildStoreError, normalize_commit_sha,
};

use super::common::{at, database};

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SHA_C: &str = "cccccccccccccccccccccccccccccccccccccccc";

#[tokio::test]
async fn records_provenance_idempotently_detects_conflicts_and_queries_by_sha() {
    let (_dir, db) = database().await;
    let rb = db.release_builds();

    let first = rb
        .record_provenance(
            RecordBuildProvenanceInput {
                platform: ReleaseBuildPlatform::Ios,
                repo: "Acme/App".to_owned(),
                build_number: "104".to_owned(),
                version: Some("1.4.0".to_owned()),
                commit_sha: SHA_A.to_uppercase(),
                parent_commit_sha: None,
                commit_shas: vec![SHA_B.to_owned()],
                release_tag: Some("v1.4.0-ios.104".to_owned()),
                published_at: at(10),
                source: "ci_release".to_owned(),
                actor_kind: ActorKind::System,
                allowed_spaces: None,
            },
            at(10),
        )
        .await
        .unwrap();
    assert!(first.created);
    assert_eq!(first.build.repo, "acme/app");
    assert_eq!(first.build.commit_sha, SHA_A);
    assert_eq!(first.build.commit_count, 2);
    assert_eq!(first.matched_thread_ids, []);
    assert_eq!(first.affected_thread_ids, []);
    assert_eq!(first.linked_evidence_count, 0);

    // Idempotent replay with same commit SHA succeeds without creating a duplicate row.
    let replay = rb
        .record_provenance(
            RecordBuildProvenanceInput {
                platform: ReleaseBuildPlatform::Ios,
                repo: "acme/app".to_owned(),
                build_number: "104".to_owned(),
                version: Some("1.4.0".to_owned()),
                commit_sha: SHA_A.to_owned(),
                parent_commit_sha: Some(SHA_B.to_owned()),
                commit_shas: vec![SHA_C.to_owned()],
                release_tag: Some("v1.4.0-ios.104".to_owned()),
                published_at: at(11),
                source: "ci_release".to_owned(),
                actor_kind: ActorKind::System,
                allowed_spaces: None,
            },
            at(11),
        )
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(replay.build.id, first.build.id);
    assert_eq!(replay.build.commit_count, 3);
    assert_eq!(replay.build.parent_commit_sha.as_deref(), Some(SHA_B));

    // Different commit SHA for the same (platform, repo, build_number) is a conflict.
    let conflict = rb
        .record_provenance(
            RecordBuildProvenanceInput {
                platform: ReleaseBuildPlatform::Ios,
                repo: "acme/app".to_owned(),
                build_number: "104".to_owned(),
                version: None,
                commit_sha: SHA_C.to_owned(),
                parent_commit_sha: None,
                commit_shas: Vec::new(),
                release_tag: None,
                published_at: at(12),
                source: "ci_release".to_owned(),
                actor_kind: ActorKind::System,
                allowed_spaces: None,
            },
            at(12),
        )
        .await;
    assert!(matches!(conflict, Err(ReleaseBuildStoreError::Conflict(_))));

    // Query helpers return tracked repos, latest tag, and builds containing a commit SHA.
    assert!(rb.tracked_repos().await.unwrap().contains("acme/app"));
    assert_eq!(
        rb.latest_release_tag_for_repo(ReleaseBuildPlatform::Ios, "acme/app", "other-tag")
            .await
            .unwrap()
            .as_deref(),
        Some("v1.4.0-ios.104")
    );
    assert_eq!(
        rb.latest_release_tag_for_repo(ReleaseBuildPlatform::Ios, "acme/app", "v1.4.0-ios.104")
            .await
            .unwrap(),
        None
    );
    let found = rb
        .find_builds_by_commit_sha("Acme/App", &SHA_B.to_uppercase())
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].build_number, "104");
    assert_eq!(found[0].commit_count, 3);
}

#[tokio::test]
async fn rejects_invalid_inputs_and_normalizes_shas() {
    let (_dir, db) = database().await;
    let rb = db.release_builds();

    assert_eq!(
        normalize_commit_sha(&SHA_A.to_uppercase()),
        Some(SHA_A.to_owned())
    );
    assert_eq!(normalize_commit_sha("not-a-sha"), None);

    let bad_repo = rb
        .record_provenance(
            RecordBuildProvenanceInput {
                platform: ReleaseBuildPlatform::Server,
                repo: "no-slash".to_owned(),
                build_number: "1".to_owned(),
                version: None,
                commit_sha: SHA_A.to_owned(),
                parent_commit_sha: None,
                commit_shas: Vec::new(),
                release_tag: None,
                published_at: at(1),
                source: "ci".to_owned(),
                actor_kind: ActorKind::System,
                allowed_spaces: None,
            },
            at(1),
        )
        .await;
    assert!(matches!(
        bad_repo,
        Err(ReleaseBuildStoreError::InvalidInput(_))
    ));

    let bad_sha = rb
        .record_provenance(
            RecordBuildProvenanceInput {
                platform: ReleaseBuildPlatform::Mac,
                repo: "acme/app".to_owned(),
                build_number: "1".to_owned(),
                version: None,
                commit_sha: "short".to_owned(),
                parent_commit_sha: None,
                commit_shas: Vec::new(),
                release_tag: None,
                published_at: at(1),
                source: "ci".to_owned(),
                actor_kind: ActorKind::System,
                allowed_spaces: None,
            },
            at(1),
        )
        .await;
    assert!(matches!(
        bad_sha,
        Err(ReleaseBuildStoreError::InvalidInput(_))
    ));
}
