// License: PolyForm-Noncommercial-1.0.0

//! Commit-to-build provenance storage and indexed linking into `work_item_evidence` (`in_build`).

use std::collections::{BTreeSet, HashMap, HashSet};

use jiff::Timestamp;
use opensecond_core::builds::{BuildReport, Platform as LegacyPlatform};
use opensecond_core::work_item::{
    ActorKind, CheckKind, EvidenceKind, EvidenceState, EvidenceTrustLevel, PrEvidenceInfo,
    WorkEventKind, WorkStatus, canonicalize_github_repo, parse_pr_target_ref,
};
use opensecond_core::{RoomId, SpaceId};
use sea_orm::sea_query::{Expr, Func, OnConflict};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, ExprTrait, IntoActiveModel, QueryFilter, QueryOrder, QuerySelect,
};
use serde_json::json;

use crate::entity::{
    latest_build, release_build, release_build_commit, room, thread_work, work_item_check,
    work_item_evidence,
};
use crate::time::{instant, millis};
use crate::work_items::{NewWorkEvent, append_event_in_tx, record_thread_sync_in_tx};
use crate::{DbError, begin_write};

const MAX_BUILD_NUMBER_CHARS: usize = 64;
const MAX_COMMIT_SHAS: usize = 2_000;
const SHA_QUERY_CHUNK: usize = 500;

/// Platform supported by release build provenance records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReleaseBuildPlatform {
    /// iOS app build.
    Ios,
    /// macOS app build.
    Mac,
    /// Server binary or container build.
    Server,
}

impl ReleaseBuildPlatform {
    /// All supported release-build platforms.
    pub const ALL: [Self; 3] = [Self::Ios, Self::Mac, Self::Server];

    /// Canonical lowercase storage and wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ios => "ios",
            Self::Mac => "mac",
            Self::Server => "server",
        }
    }

    /// Parses a lowercase platform identifier (`ios`, `mac`, or `server`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ios" => Some(Self::Ios),
            "mac" => Some(Self::Mac),
            "server" => Some(Self::Server),
            _ => None,
        }
    }

    const fn legacy_platform(self) -> Option<LegacyPlatform> {
        match self {
            Self::Ios => Some(LegacyPlatform::Ios),
            Self::Mac => Some(LegacyPlatform::Mac),
            Self::Server => None,
        }
    }
}

/// Persisted release build provenance record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredReleaseBuild {
    /// Row identifier.
    pub id: i64,
    /// Target platform (`ios`, `mac`, or `server`).
    pub platform: ReleaseBuildPlatform,
    /// Canonical lowercase repository slug (`owner/repo`).
    pub repo: String,
    /// Build number or identifier.
    pub build_number: String,
    /// Optional marketing version string.
    pub version: Option<String>,
    /// Built commit SHA (40 lowercase hex chars).
    pub commit_sha: String,
    /// Optional parent/previous release commit SHA.
    pub parent_commit_sha: Option<String>,
    /// Optional git release tag.
    pub release_tag: Option<String>,
    /// Publication timestamp.
    pub published_at: Timestamp,
    /// Recording source identifier.
    pub source: String,
    /// Deduplicated lowercase commit SHA count stored in `release_build_commits`.
    pub commit_count: usize,
}

/// Input to [`ReleaseBuildStore::record_provenance`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordBuildProvenanceInput {
    /// Target platform.
    pub platform: ReleaseBuildPlatform,
    /// Repository slug (`owner/repo`).
    pub repo: String,
    /// Build number or identifier string (1..=64 chars).
    pub build_number: String,
    /// Optional marketing version string.
    pub version: Option<String>,
    /// Built commit SHA (40 hex chars).
    pub commit_sha: String,
    /// Optional previous/parent release commit SHA (40 hex chars).
    pub parent_commit_sha: Option<String>,
    /// Additional commit SHAs included in the build (each 40 hex chars, <= 2000 entries).
    pub commit_shas: Vec<String>,
    /// Optional release tag.
    pub release_tag: Option<String>,
    /// Build publication timestamp.
    pub published_at: Timestamp,
    /// Provenance source label (for example `ci_release`, `owner_manual`, or `github_release:jisr`).
    pub source: String,
    /// Actor kind recorded in appended `evidence_recorded` events.
    pub actor_kind: ActorKind,
    /// Optional Space containment filter (set by inbound connector webhooks for ADR 0046).
    pub allowed_spaces: Option<BTreeSet<SpaceId>>,
}

/// Outcome returned by [`ReleaseBuildStore::record_provenance`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordBuildProvenanceOutcome {
    /// Stored release build row.
    pub build: StoredReleaseBuild,
    /// Whether a new `release_builds` row was inserted (vs idempotent replay).
    pub created: bool,
    /// Work item threads (including propagated parents) that received `in_build` evidence.
    pub matched_thread_ids: Vec<RoomId>,
    /// All thread IDs whose sync watermark was bumped and should emit SSE `changeKind = "build"`.
    pub affected_thread_ids: Vec<RoomId>,
    /// Number of `work_item_evidence` `in_build` rows inserted or updated.
    pub linked_evidence_count: usize,
}

/// Errors returned by [`ReleaseBuildStore`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReleaseBuildStoreError {
    /// Input parameters failed validation (`400`).
    #[error("{0}")]
    InvalidInput(String),
    /// Existing build tuple conflicts with a different `commit_sha` (`409`).
    #[error("{0}")]
    Conflict(String),
    /// Underlying database error (`500`).
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sea_orm::DbErr> for ReleaseBuildStoreError {
    fn from(err: sea_orm::DbErr) -> Self {
        Self::Db(DbError::Query(err))
    }
}

/// Validates and lowercases a 40-character ASCII hexadecimal commit SHA.
#[must_use]
pub fn normalize_commit_sha(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() == 40 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(trimmed.to_ascii_lowercase())
    } else {
        None
    }
}

/// Reads and records release build provenance records and links matching commits to work items.
#[derive(Clone, Debug)]
pub struct ReleaseBuildStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl ReleaseBuildStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Records a release build and its commit set, optionally bumps legacy `latest_builds`, and
    /// attaches verified `in_build` evidence to matching work items and fully shipped parents.
    ///
    /// # Errors
    ///
    /// [`ReleaseBuildStoreError`].
    #[expect(
        clippy::too_many_lines,
        reason = "build record, commit set, legacy bump, commit join, parent propagation, and sync bumps execute in one atomic txn"
    )]
    pub async fn record_provenance(
        &self,
        input: RecordBuildProvenanceInput,
        now: Timestamp,
    ) -> Result<RecordBuildProvenanceOutcome, ReleaseBuildStoreError> {
        let repo = canonicalize_github_repo(&input.repo).ok_or_else(|| {
            ReleaseBuildStoreError::InvalidInput("repo must be formatted as owner/repo".to_owned())
        })?;
        let build_number = input.build_number.trim();
        if build_number.is_empty() || build_number.chars().count() > MAX_BUILD_NUMBER_CHARS {
            return Err(ReleaseBuildStoreError::InvalidInput(format!(
                "buildNumber must be between 1 and {MAX_BUILD_NUMBER_CHARS} characters"
            )));
        }
        let commit_sha = normalize_commit_sha(&input.commit_sha).ok_or_else(|| {
            ReleaseBuildStoreError::InvalidInput(
                "commitSha must be a 40-character hexadecimal SHA".to_owned(),
            )
        })?;
        let parent_commit_sha = input
            .parent_commit_sha
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| {
                normalize_commit_sha(raw).ok_or_else(|| {
                    ReleaseBuildStoreError::InvalidInput(
                        "parentCommitSha must be a 40-character hexadecimal SHA".to_owned(),
                    )
                })
            })
            .transpose()?;
        if input.commit_shas.len() > MAX_COMMIT_SHAS {
            return Err(ReleaseBuildStoreError::InvalidInput(format!(
                "commitShas must contain at most {MAX_COMMIT_SHAS} entries"
            )));
        }
        let source = input.source.trim();
        if source.is_empty() {
            return Err(ReleaseBuildStoreError::InvalidInput(
                "source must not be empty".to_owned(),
            ));
        }
        let version = input
            .version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let release_tag = input
            .release_tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let mut sha_set = BTreeSet::new();
        sha_set.insert(commit_sha.clone());
        for raw in &input.commit_shas {
            let norm = normalize_commit_sha(raw).ok_or_else(|| {
                ReleaseBuildStoreError::InvalidInput(format!(
                    "invalid commitSha entry '{raw}': expected 40-character hexadecimal SHA"
                ))
            })?;
            sha_set.insert(norm);
        }

        let txn = begin_write(&self.conn).await?;
        let repo_was_untracked = release_build::Entity::find()
            .filter(release_build::Column::Repo.eq(&repo))
            .one(&txn)
            .await?
            .is_none();

        let existing = release_build::Entity::find()
            .filter(release_build::Column::Platform.eq(input.platform.as_str()))
            .filter(release_build::Column::Repo.eq(&repo))
            .filter(release_build::Column::BuildNumber.eq(build_number))
            .one(&txn)
            .await?;

        let (model, created) = if let Some(prev) = existing {
            if !prev.commit_sha.eq_ignore_ascii_case(&commit_sha) {
                return Err(ReleaseBuildStoreError::Conflict(format!(
                    "build {} {} #{} already recorded for commit {}",
                    input.platform.as_str(),
                    repo,
                    build_number,
                    prev.commit_sha
                )));
            }
            let next_version = prev.version.clone().or_else(|| version.clone());
            let next_parent = prev
                .parent_commit_sha
                .clone()
                .or_else(|| parent_commit_sha.clone());
            let next_tag = prev.release_tag.clone().or_else(|| release_tag.clone());
            let needs_update = next_version != prev.version
                || next_parent != prev.parent_commit_sha
                || next_tag != prev.release_tag;
            let updated = if needs_update {
                let mut active = prev.into_active_model();
                active.version = Set(next_version);
                active.parent_commit_sha = Set(next_parent);
                active.release_tag = Set(next_tag);
                active.update(&txn).await?
            } else {
                prev
            };
            (updated, false)
        } else {
            let inserted = release_build::ActiveModel {
                platform: Set(input.platform.as_str().to_owned()),
                repo: Set(repo.clone()),
                build_number: Set(build_number.to_owned()),
                version: Set(version.clone()),
                commit_sha: Set(commit_sha.clone()),
                parent_commit_sha: Set(parent_commit_sha.clone()),
                release_tag: Set(release_tag.clone()),
                published_at_ms: Set(millis(input.published_at)),
                source: Set(source.to_owned()),
                ..Default::default()
            }
            .insert(&txn)
            .await?;
            (inserted, true)
        };

        for sha in &sha_set {
            release_build_commit::Entity::insert(release_build_commit::ActiveModel {
                build_id: Set(model.id),
                commit_sha: Set(sha.clone()),
            })
            .on_conflict_do_nothing_on([
                release_build_commit::Column::BuildId,
                release_build_commit::Column::CommitSha,
            ])
            .exec(&txn)
            .await?;
        }

        // Legacy `latest_builds` compatibility bump (strictly monotonic upward).
        if let Some(legacy_platform) = input.platform.legacy_platform()
            && let Ok(parsed_num) = build_number.parse::<u32>()
            && let Ok(report) = BuildReport::new(legacy_platform.as_str(), f64::from(parsed_num))
        {
            bump_latest_build_in_tx(&txn, report).await?;
        }

        // Load stored commit count for response DTO.
        let stored_commits = release_build_commit::Entity::find()
            .select_only()
            .column(release_build_commit::Column::CommitSha)
            .filter(release_build_commit::Column::BuildId.eq(model.id))
            .into_tuple::<String>()
            .all(&txn)
            .await?;
        let mut all_query_shas = sha_set;
        for sha in &stored_commits {
            all_query_shas.insert(sha.to_ascii_lowercase());
        }
        let stored_build = row_to_stored_build(model.clone(), stored_commits.len())?;

        // Match verified merged PR or passed commit evidence in the same repo.
        let sha_vec: Vec<String> = all_query_shas.into_iter().collect();
        let mut matched_threads: BTreeSet<RoomId> = BTreeSet::new();
        let mut parent_candidates: BTreeSet<RoomId> = BTreeSet::new();
        let mut affected_threads: BTreeSet<RoomId> = BTreeSet::new();
        let mut linked_evidence_count = 0usize;

        let evidence_matches = find_matching_evidence_for_shas_in_tx(&txn, &repo, &sha_vec).await?;
        let mut thread_ids: Vec<i64> = evidence_matches.iter().map(|e| e.thread_id).collect();
        thread_ids.sort_unstable();
        thread_ids.dedup();
        let (thread_spaces, thread_parents) = load_thread_meta_in_tx(&txn, &thread_ids).await?;

        for tid_raw in thread_ids {
            let tid = RoomId::new(tid_raw);
            let Some(space_id) = thread_spaces.get(&tid_raw).copied() else {
                continue;
            };
            if let Some(allowed) = input.allowed_spaces.as_ref()
                && !allowed.contains(&space_id)
            {
                continue;
            }
            let (_ev_id, changed) =
                upsert_in_build_evidence_in_tx(&txn, tid, &stored_build, input.actor_kind, now)
                    .await?;
            if changed {
                linked_evidence_count += 1;
            }
            matched_threads.insert(tid);
            affected_threads.insert(tid);
            record_thread_sync_in_tx(&txn, tid, now).await?;
            if let Some(pid) = thread_parents.get(&tid_raw).copied().flatten() {
                parent_candidates.insert(pid);
            }
        }

        // Propagate sync to parents, and attach `in_build` to parent once ALL of its code
        // children have shipped in a verified build or deploy.
        if !parent_candidates.is_empty() {
            let p_raw: Vec<i64> = parent_candidates.iter().map(|r| r.get()).collect();
            let (parent_spaces, _) = load_thread_meta_in_tx(&txn, &p_raw).await?;
            for pid in parent_candidates {
                let Some(space_id) = parent_spaces.get(&pid.get()).copied() else {
                    continue;
                };
                if let Some(allowed) = input.allowed_spaces.as_ref()
                    && !allowed.contains(&space_id)
                {
                    continue;
                }
                affected_threads.insert(pid);
                record_thread_sync_in_tx(&txn, pid, now).await?;
                if propagate_child_builds_to_parent_in_tx(&txn, pid, input.actor_kind, now).await? {
                    linked_evidence_count += 1;
                    matched_threads.insert(pid);
                }
            }
        }

        // When a repo becomes build-tracked for the first time, bump sync watermarks on existing
        // items targeting that repo so clients see `buildTrackingEnabled: true` immediately.
        if repo_was_untracked {
            let repo_threads = find_threads_referencing_repo_in_tx(&txn, &repo).await?;
            let r_raw: Vec<i64> = repo_threads.iter().map(|r| r.get()).collect();
            let (r_spaces, r_parents) = load_thread_meta_in_tx(&txn, &r_raw).await?;
            for tid in repo_threads {
                let Some(space_id) = r_spaces.get(&tid.get()).copied() else {
                    continue;
                };
                if let Some(allowed) = input.allowed_spaces.as_ref()
                    && !allowed.contains(&space_id)
                {
                    continue;
                }
                if affected_threads.insert(tid) {
                    record_thread_sync_in_tx(&txn, tid, now).await?;
                }
                if let Some(pid) = r_parents.get(&tid.get()).copied().flatten() {
                    let pid_allowed = match input.allowed_spaces.as_ref() {
                        Some(allowed) => {
                            let (ps, _) = load_thread_meta_in_tx(&txn, &[pid.get()]).await?;
                            ps.get(&pid.get()).is_some_and(|s| allowed.contains(s))
                        }
                        None => true,
                    };
                    if pid_allowed && affected_threads.insert(pid) {
                        record_thread_sync_in_tx(&txn, pid, now).await?;
                    }
                }
            }
        }

        txn.commit().await?;
        Ok(RecordBuildProvenanceOutcome {
            build: stored_build,
            created,
            matched_thread_ids: matched_threads.into_iter().collect(),
            affected_thread_ids: affected_threads.into_iter().collect(),
            linked_evidence_count,
        })
    }

    /// Returns the canonical lowercase set of repositories that have at least one recorded
    /// `release_builds` row.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn tracked_repos(&self) -> Result<HashSet<String>, DbError> {
        tracked_repos_in_tx(&self.read_conn).await
    }

    /// Returns the most recently published release tag for `(platform, repo)` (excluding
    /// `exclude_tag`), if any.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn latest_release_tag_for_repo(
        &self,
        platform: ReleaseBuildPlatform,
        repo: &str,
        exclude_tag: &str,
    ) -> Result<Option<String>, DbError> {
        let Some(canonical_repo) = canonicalize_github_repo(repo) else {
            return Ok(None);
        };
        let exclude = exclude_tag.trim();
        let rows = release_build::Entity::find()
            .filter(release_build::Column::Platform.eq(platform.as_str()))
            .filter(release_build::Column::Repo.eq(&canonical_repo))
            .filter(release_build::Column::ReleaseTag.is_not_null())
            .order_by_desc(release_build::Column::PublishedAtMs)
            .order_by_desc(release_build::Column::Id)
            .all(&self.read_conn)
            .await?;
        Ok(rows.into_iter().find_map(|row| {
            let tag = row.release_tag?;
            let trimmed = tag.trim();
            (!trimmed.is_empty() && trimmed != exclude).then(|| trimmed.to_owned())
        }))
    }

    /// Finds recorded release builds in `repo` whose commit set includes `commit_sha`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::CorruptValue`].
    pub async fn find_builds_by_commit_sha(
        &self,
        repo: &str,
        commit_sha: &str,
    ) -> Result<Vec<StoredReleaseBuild>, DbError> {
        let Some(canonical_repo) = canonicalize_github_repo(repo) else {
            return Ok(Vec::new());
        };
        let Some(norm_sha) = normalize_commit_sha(commit_sha) else {
            return Ok(Vec::new());
        };
        let build_ids: Vec<i64> = release_build_commit::Entity::find()
            .select_only()
            .column(release_build_commit::Column::BuildId)
            .filter(
                Expr::expr(Func::lower(Expr::col(
                    release_build_commit::Column::CommitSha,
                )))
                .eq(norm_sha),
            )
            .into_tuple()
            .all(&self.read_conn)
            .await?;
        if build_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = release_build::Entity::find()
            .filter(release_build::Column::Id.is_in(build_ids))
            .filter(release_build::Column::Repo.eq(&canonical_repo))
            .order_by_asc(release_build::Column::PublishedAtMs)
            .order_by_asc(release_build::Column::Id)
            .all(&self.read_conn)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let count = release_build_commit::Entity::find()
                .select_only()
                .column(release_build_commit::Column::CommitSha)
                .filter(release_build_commit::Column::BuildId.eq(row.id))
                .into_tuple::<String>()
                .all(&self.read_conn)
                .await?
                .len();
            out.push(row_to_stored_build(row, count)?);
        }
        Ok(out)
    }
}

/// Loads all canonical lowercase repository slugs present in `release_builds`.
pub(crate) async fn tracked_repos_in_tx(
    conn: &impl ConnectionTrait,
) -> Result<HashSet<String>, DbError> {
    let repos: Vec<String> = release_build::Entity::find()
        .select_only()
        .column(release_build::Column::Repo)
        .distinct()
        .into_tuple()
        .all(conn)
        .await?;
    Ok(repos
        .into_iter()
        .filter_map(|r| canonicalize_github_repo(&r))
        .collect())
}

/// Extracts a canonical lowercase `owner/repo` slug from PR/CI/commit evidence fields.
pub(crate) fn repo_from_evidence_fields(
    kind: EvidenceKind,
    external_id: Option<&str>,
    external_uri: &str,
    payload_json: &str,
) -> Option<String> {
    if let Some(ext_id) = external_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((repo, _)) = parse_pr_target_ref(ext_id) {
            return Some(repo);
        }
        if let Some(rest) = ext_id.strip_prefix("github:") {
            let slug = rest.split(['#', '@', ':']).next().unwrap_or(rest);
            if let Some(repo) = canonicalize_github_repo(slug) {
                return Some(repo);
            }
        }
    }
    if kind == EvidenceKind::Pr
        && let Ok(pr) = serde_json::from_str::<PrEvidenceInfo>(payload_json)
        && let Some(repo) = canonicalize_github_repo(&pr.repo)
    {
        return Some(repo);
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(payload_json)
        && let Some(repo_str) = val.get("repo").and_then(serde_json::Value::as_str)
        && let Some(repo) = canonicalize_github_repo(repo_str)
    {
        return Some(repo);
    }
    let uri = external_uri.trim();
    if let Some(rest) = uri
        .strip_prefix("https://github.com/")
        .or_else(|| uri.strip_prefix("http://github.com/"))
    {
        let mut parts = rest.split('/');
        if let (Some(owner), Some(name)) = (parts.next(), parts.next()) {
            let candidate = format!("{owner}/{name}");
            return canonicalize_github_repo(&candidate);
        }
    }
    None
}

/// Attaches any already-recorded `release_builds` rows containing `commit_sha` (for `repo`) onto
/// `thread_id` as verified `in_build` evidence, and propagates to `parent_thread_id` when all of
/// the parent's code children have shipped. Handles out-of-order arrival where build provenance is
/// posted before the merged PR webhook arrives.
pub(crate) async fn attach_existing_builds_for_commit_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
    parent_thread_id: Option<RoomId>,
    repo: &str,
    commit_sha: &str,
    now: Timestamp,
) -> Result<Vec<RoomId>, DbError> {
    let Some(canonical_repo) = canonicalize_github_repo(repo) else {
        return Ok(Vec::new());
    };
    let Some(norm_sha) = normalize_commit_sha(commit_sha) else {
        return Ok(Vec::new());
    };
    let build_ids: Vec<i64> = release_build_commit::Entity::find()
        .select_only()
        .column(release_build_commit::Column::BuildId)
        .filter(
            Expr::expr(Func::lower(Expr::col(
                release_build_commit::Column::CommitSha,
            )))
            .eq(norm_sha),
        )
        .into_tuple()
        .all(conn)
        .await?;
    if build_ids.is_empty() {
        return Ok(Vec::new());
    }
    let builds = release_build::Entity::find()
        .filter(release_build::Column::Id.is_in(build_ids))
        .filter(release_build::Column::Repo.eq(&canonical_repo))
        .order_by_asc(release_build::Column::PublishedAtMs)
        .order_by_asc(release_build::Column::Id)
        .all(conn)
        .await?;
    if builds.is_empty() {
        return Ok(Vec::new());
    }

    let mut stored_builds = Vec::with_capacity(builds.len());
    for row in builds {
        let stored = row_to_stored_build(row, 0)?;
        let _ = upsert_in_build_evidence_in_tx(conn, thread_id, &stored, ActorKind::System, now)
            .await?;
        stored_builds.push(stored);
    }

    let mut propagated = Vec::new();
    if let Some(pid) = parent_thread_id
        && propagate_child_builds_to_parent_in_tx(conn, pid, ActorKind::System, now).await?
    {
        record_thread_sync_in_tx(conn, pid, now).await?;
        propagated.push(pid);
    }
    Ok(propagated)
}

fn row_to_stored_build(
    row: release_build::Model,
    commit_count: usize,
) -> Result<StoredReleaseBuild, DbError> {
    let platform =
        ReleaseBuildPlatform::parse(&row.platform).ok_or_else(|| DbError::CorruptValue {
            column: "release_builds.platform",
            value: row.platform,
        })?;
    Ok(StoredReleaseBuild {
        id: row.id,
        platform,
        repo: row.repo,
        build_number: row.build_number,
        version: row.version,
        commit_sha: row.commit_sha,
        parent_commit_sha: row.parent_commit_sha,
        release_tag: row.release_tag,
        published_at: instant(row.published_at_ms)?,
        source: row.source,
        commit_count,
    })
}

async fn bump_latest_build_in_tx(
    conn: &impl ConnectionTrait,
    report: BuildReport,
) -> Result<(), DbError> {
    let key = report.platform.as_str();
    let existing = latest_build::Entity::find_by_id(key.to_owned())
        .one(conn)
        .await?;
    let next = match existing.and_then(|row| u32::try_from(row.number).ok()) {
        Some(prev) if prev >= report.number => prev,
        _ => report.number,
    };
    latest_build::Entity::insert(latest_build::ActiveModel {
        platform: Set(key.to_owned()),
        number: Set(i64::from(next)),
    })
    .on_conflict(
        OnConflict::column(latest_build::Column::Platform)
            .update_column(latest_build::Column::Number)
            .to_owned(),
    )
    .exec(conn)
    .await?;
    Ok(())
}

async fn find_matching_evidence_for_shas_in_tx(
    conn: &impl ConnectionTrait,
    canonical_repo: &str,
    shas: &[String],
) -> Result<Vec<work_item_evidence::Model>, DbError> {
    let mut matched = Vec::new();
    for chunk in shas.chunks(SHA_QUERY_CHUNK) {
        let rows = work_item_evidence::Entity::find()
            .filter(
                work_item_evidence::Column::Kind
                    .is_in([EvidenceKind::Pr.as_str(), EvidenceKind::Commit.as_str()]),
            )
            .filter(work_item_evidence::Column::State.is_in([
                EvidenceState::Merged.as_str(),
                EvidenceState::Passed.as_str(),
            ]))
            .filter(
                work_item_evidence::Column::TrustLevel
                    .ne(EvidenceTrustLevel::UnverifiedClaim.as_str()),
            )
            .filter(
                Expr::expr(Func::lower(Expr::col(
                    work_item_evidence::Column::CommitSha,
                )))
                .is_in(chunk.iter().cloned()),
            )
            .all(conn)
            .await?;
        for row in rows {
            let Some(kind) = EvidenceKind::parse(&row.kind) else {
                continue;
            };
            let ev_repo = repo_from_evidence_fields(
                kind,
                row.external_id.as_deref(),
                &row.external_uri,
                &row.payload_json,
            );
            if ev_repo.as_deref() == Some(canonical_repo) {
                matched.push(row);
            }
        }
    }
    Ok(matched)
}

async fn find_threads_referencing_repo_in_tx(
    conn: &impl ConnectionTrait,
    canonical_repo: &str,
) -> Result<Vec<RoomId>, DbError> {
    let mut ids = BTreeSet::new();
    let ev_rows = work_item_evidence::Entity::find()
        .filter(work_item_evidence::Column::Kind.is_in([
            EvidenceKind::Pr.as_str(),
            EvidenceKind::CiSuite.as_str(),
            EvidenceKind::Commit.as_str(),
        ]))
        .all(conn)
        .await?;
    for row in ev_rows {
        let Some(kind) = EvidenceKind::parse(&row.kind) else {
            continue;
        };
        if repo_from_evidence_fields(
            kind,
            row.external_id.as_deref(),
            &row.external_uri,
            &row.payload_json,
        )
        .as_deref()
            == Some(canonical_repo)
        {
            ids.insert(RoomId::new(row.thread_id));
        }
    }
    let like_pattern = format!("github:{canonical_repo}#%");
    let check_rows = work_item_check::Entity::find()
        .filter(
            work_item_check::Column::Kind
                .is_in([CheckKind::PrMerged.as_str(), CheckKind::CiGreen.as_str()]),
        )
        .filter(
            Expr::expr(Func::lower(Expr::col(work_item_check::Column::TargetRef)))
                .like(&like_pattern),
        )
        .all(conn)
        .await?;
    for row in check_rows {
        if let Some(target_ref) = row.target_ref.as_deref()
            && parse_pr_target_ref(target_ref).is_some_and(|(r, _)| r == canonical_repo)
        {
            ids.insert(RoomId::new(row.thread_id));
        }
    }
    Ok(ids.into_iter().collect())
}

async fn load_thread_meta_in_tx(
    conn: &impl ConnectionTrait,
    thread_ids: &[i64],
) -> Result<(HashMap<i64, SpaceId>, HashMap<i64, Option<RoomId>>), DbError> {
    if thread_ids.is_empty() {
        return Ok((HashMap::new(), HashMap::new()));
    }
    let rooms = room::Entity::find()
        .filter(room::Column::Id.is_in(thread_ids.iter().copied()))
        .all(conn)
        .await?;
    let spaces = rooms
        .into_iter()
        .map(|r| (r.id, SpaceId::new(r.space_id)))
        .collect();
    let tws = thread_work::Entity::find()
        .filter(thread_work::Column::RoomId.is_in(thread_ids.iter().copied()))
        .all(conn)
        .await?;
    let parents = tws
        .into_iter()
        .map(|tw| (tw.room_id, tw.parent_thread_id.map(RoomId::new)))
        .collect();
    Ok((spaces, parents))
}

async fn upsert_in_build_evidence_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
    build: &StoredReleaseBuild,
    actor_kind: ActorKind,
    now: Timestamp,
) -> Result<(i64, bool), DbError> {
    let external_uri = format!(
        "opensecond:build:{}:{}:{}",
        build.platform.as_str(),
        build.repo,
        build.build_number
    );
    let external_id = format!(
        "build:{}:{}#{}",
        build.platform.as_str(),
        build.repo,
        build.build_number
    );
    let payload_json = json!({
        "platform": build.platform.as_str(),
        "buildNumber": build.build_number,
        "version": build.version,
        "commitSha": build.commit_sha,
        "releaseTag": build.release_tag,
        "publishedAt": build.published_at.to_string(),
    })
    .to_string();
    let observed_ms = millis(build.published_at);
    let updated_ms = millis(now);

    let existing = work_item_evidence::Entity::find()
        .filter(work_item_evidence::Column::ThreadId.eq(thread_id.get()))
        .filter(work_item_evidence::Column::Kind.eq(EvidenceKind::InBuild.as_str()))
        .filter(work_item_evidence::Column::ExternalUri.eq(&external_uri))
        .one(conn)
        .await?;

    let (ev_id, changed) = if let Some(prev) = existing {
        if prev.payload_json != payload_json || prev.state != EvidenceState::Passed.as_str() {
            let mut active = prev.into_active_model();
            active.external_id = Set(Some(external_id));
            active.commit_sha = Set(Some(build.commit_sha.clone()));
            active.state = Set(EvidenceState::Passed.as_str().to_owned());
            active.trust_level = Set(EvidenceTrustLevel::VerifiedExternal.as_str().to_owned());
            active.source_plugin = Set(build.source.clone());
            active.payload_json = Set(payload_json);
            active.observed_at_ms = Set(observed_ms);
            active.updated_at_ms = Set(updated_ms);
            let updated = active.update(conn).await?;
            (updated.id, true)
        } else {
            (prev.id, false)
        }
    } else {
        let inserted = work_item_evidence::ActiveModel {
            thread_id: Set(thread_id.get()),
            kind: Set(EvidenceKind::InBuild.as_str().to_owned()),
            external_uri: Set(external_uri),
            external_id: Set(Some(external_id)),
            commit_sha: Set(Some(build.commit_sha.clone())),
            state: Set(EvidenceState::Passed.as_str().to_owned()),
            trust_level: Set(EvidenceTrustLevel::VerifiedExternal.as_str().to_owned()),
            source_plugin: Set(build.source.clone()),
            payload_json: Set(payload_json),
            observed_at_ms: Set(observed_ms),
            updated_at_ms: Set(updated_ms),
            ..Default::default()
        }
        .insert(conn)
        .await?;
        (inserted.id, true)
    };

    let idem_key = format!(
        "build_provenance:{}:{}:{}:thread-{}",
        build.platform.as_str(),
        build.repo,
        build.build_number,
        thread_id.get()
    );
    let _ = append_event_in_tx(
        conn,
        &NewWorkEvent {
            thread_id,
            kind: WorkEventKind::EvidenceRecorded,
            from_status: None,
            to_status: None,
            actor_kind,
            actor_id: Some(build.source.clone()),
            reason: Some(format!("Included in build {}", build.build_number)),
            evidence_id: Some(ev_id),
            payload_json: json!({
                "kind": EvidenceKind::InBuild.as_str(),
                "platform": build.platform.as_str(),
                "repo": build.repo,
                "buildNumber": build.build_number,
                "commitSha": build.commit_sha,
            })
            .to_string(),
            idempotency_key: Some(idem_key),
            at: now,
        },
    )
    .await?;

    Ok((ev_id, changed))
}

fn is_eligible_propagation_child(tw: &thread_work::Model) -> bool {
    tw.work_status.as_deref() != Some(WorkStatus::Canceled.as_str())
        && tw.status != "canceled"
        && (tw.child_required || tw.work_status.as_deref() == Some(WorkStatus::Done.as_str()))
}

async fn all_code_children_shipped_in_tx(
    conn: &impl ConnectionTrait,
    parent_thread_id: RoomId,
) -> Result<bool, DbError> {
    let Some(parent_tw) = thread_work::Entity::find_by_id(parent_thread_id.get())
        .one(conn)
        .await?
    else {
        return Ok(false);
    };
    if parent_tw.work_status.as_deref() != Some(WorkStatus::Done.as_str()) {
        return Ok(false);
    }

    let children = thread_work::Entity::find()
        .filter(thread_work::Column::ParentThreadId.eq(parent_thread_id.get()))
        .filter(thread_work::Column::Kind.is_null())
        .all(conn)
        .await?;
    let active_children: Vec<_> = children
        .into_iter()
        .filter(is_eligible_propagation_child)
        .collect();
    if active_children.is_empty() {
        return Ok(false);
    }
    if active_children
        .iter()
        .any(|tw| tw.child_required && tw.work_status.as_deref() != Some(WorkStatus::Done.as_str()))
    {
        return Ok(false);
    }
    let active_child_ids: Vec<i64> = active_children.into_iter().map(|tw| tw.room_id).collect();

    let checks = work_item_check::Entity::find()
        .filter(work_item_check::Column::ThreadId.is_in(active_child_ids.clone()))
        .filter(
            work_item_check::Column::Kind
                .is_in([CheckKind::PrMerged.as_str(), CheckKind::CiGreen.as_str()]),
        )
        .all(conn)
        .await?;
    let evidence = work_item_evidence::Entity::find()
        .filter(work_item_evidence::Column::ThreadId.is_in(active_child_ids))
        .all(conn)
        .await?;

    let mut code_children = HashSet::new();
    let mut shipped_children = HashSet::new();
    for check in checks {
        code_children.insert(check.thread_id);
    }
    for ev in evidence {
        if ev.trust_level == EvidenceTrustLevel::UnverifiedClaim.as_str() {
            continue;
        }
        if matches!(ev.kind.as_str(), "pr" | "commit") {
            code_children.insert(ev.thread_id);
        }
        if matches!(ev.kind.as_str(), "in_build" | "deployed")
            && ev.state == EvidenceState::Passed.as_str()
        {
            shipped_children.insert(ev.thread_id);
        }
    }
    if code_children.is_empty() {
        return Ok(false);
    }
    Ok(code_children
        .iter()
        .all(|cid| shipped_children.contains(cid)))
}

fn repo_from_build_external_id(external_id: Option<&str>) -> Option<String> {
    let rest = external_id?.trim().strip_prefix("build:")?;
    let (_platform, repo_and_build) = rest.split_once(':')?;
    let repo = repo_and_build.split('#').next()?;
    canonicalize_github_repo(repo)
}

/// Propagates the newest verified child `in_build` evidence onto a `Done` parent once every
/// required non-canceled child is `Done` and every non-canceled code child has shipped.
pub(crate) async fn propagate_child_builds_to_parent_in_tx(
    conn: &impl ConnectionTrait,
    parent_thread_id: RoomId,
    actor_kind: ActorKind,
    now: Timestamp,
) -> Result<bool, DbError> {
    if !all_code_children_shipped_in_tx(conn, parent_thread_id).await? {
        return Ok(false);
    }
    let children = thread_work::Entity::find()
        .filter(thread_work::Column::ParentThreadId.eq(parent_thread_id.get()))
        .filter(thread_work::Column::Kind.is_null())
        .all(conn)
        .await?;
    let active_child_ids: Vec<i64> = children
        .into_iter()
        .filter(is_eligible_propagation_child)
        .map(|tw| tw.room_id)
        .collect();
    if active_child_ids.is_empty() {
        return Ok(false);
    }

    let latest_ev = work_item_evidence::Entity::find()
        .filter(work_item_evidence::Column::ThreadId.is_in(active_child_ids))
        .filter(work_item_evidence::Column::Kind.eq(EvidenceKind::InBuild.as_str()))
        .filter(work_item_evidence::Column::State.eq(EvidenceState::Passed.as_str()))
        .filter(
            work_item_evidence::Column::TrustLevel.ne(EvidenceTrustLevel::UnverifiedClaim.as_str()),
        )
        .order_by_desc(work_item_evidence::Column::ObservedAtMs)
        .order_by_desc(work_item_evidence::Column::Id)
        .one(conn)
        .await?;
    let Some(ev) = latest_ev else {
        return Ok(false);
    };
    let Ok(info) =
        serde_json::from_str::<opensecond_core::work_item::BuildEvidenceInfo>(&ev.payload_json)
    else {
        return Ok(false);
    };
    let Some(platform) = ReleaseBuildPlatform::parse(&info.platform) else {
        return Ok(false);
    };
    let Some(repo) = repo_from_evidence_fields(
        EvidenceKind::InBuild,
        ev.external_id.as_deref(),
        &ev.external_uri,
        &ev.payload_json,
    )
    .or_else(|| repo_from_build_external_id(ev.external_id.as_deref())) else {
        return Ok(false);
    };
    let published_at = instant(ev.observed_at_ms)?;
    let stored = StoredReleaseBuild {
        id: 0,
        platform,
        repo,
        build_number: info.build_number,
        version: info.version,
        commit_sha: info.commit_sha,
        parent_commit_sha: None,
        release_tag: info.release_tag,
        published_at,
        source: ev.source_plugin,
        commit_count: 0,
    };
    let (_ev_id, changed) =
        upsert_in_build_evidence_in_tx(conn, parent_thread_id, &stored, actor_kind, now).await?;
    Ok(changed)
}
