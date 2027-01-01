// License: PolyForm-Noncommercial-1.0.0

//! Commit-to-build provenance storage (`release_builds`, `release_build_commits`).

use std::collections::{BTreeSet, HashSet};

use jiff::Timestamp;
use opensecond_core::builds::{BuildReport, Platform as LegacyPlatform};
use opensecond_core::work_item::{ActorKind, canonicalize_github_repo};
use opensecond_core::{RoomId, SpaceId};
use sea_orm::sea_query::{Expr, Func, OnConflict};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, ExprTrait, IntoActiveModel, QueryFilter, QueryOrder, QuerySelect,
};

use crate::entity::{latest_build, release_build, release_build_commit};
use crate::time::{instant, millis};
use crate::{DbError, begin_write};

const MAX_BUILD_NUMBER_CHARS: usize = 64;
const MAX_COMMIT_SHAS: usize = 2_000;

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
    /// Actor kind recorded by provenance consumers.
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
    /// Thread IDs matched by plugins (always empty in Core; task plugins own evidence linking).
    pub matched_thread_ids: Vec<RoomId>,
    /// Affected thread IDs (always empty in Core; task plugins own evidence linking).
    pub affected_thread_ids: Vec<RoomId>,
    /// Number of linked evidence rows (always `0` in Core).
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

/// Reads and records release build provenance records (`release_builds`, `release_build_commits`).
#[derive(Clone, Debug)]
pub struct ReleaseBuildStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl ReleaseBuildStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Records a release build and its commit set, and optionally bumps legacy `latest_builds`.
    ///
    /// # Errors
    ///
    /// [`ReleaseBuildStoreError`].
    #[expect(
        clippy::too_many_lines,
        reason = "validates build provenance inputs and records release_builds, commits, and latest_builds atomically"
    )]
    pub async fn record_provenance(
        &self,
        input: RecordBuildProvenanceInput,
        _now: Timestamp,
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
        let stored_build = row_to_stored_build(model, stored_commits.len())?;

        txn.commit().await?;
        Ok(RecordBuildProvenanceOutcome {
            build: stored_build,
            created,
            matched_thread_ids: Vec::new(),
            affected_thread_ids: Vec::new(),
            linked_evidence_count: 0,
        })
    }

    /// Returns the canonical lowercase set of repositories that have at least one recorded
    /// `release_builds` row.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn tracked_repos(&self) -> Result<HashSet<String>, DbError> {
        let repos: Vec<String> = release_build::Entity::find()
            .select_only()
            .column(release_build::Column::Repo)
            .distinct()
            .into_tuple()
            .all(&self.read_conn)
            .await?;
        Ok(repos
            .into_iter()
            .filter_map(|r| canonicalize_github_repo(&r))
            .collect())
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
