// License: PolyForm-Noncommercial-1.0.0

//! `release_builds`: repository- and commit-scoped release build provenance records.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One recorded release build for a `(platform, repo, build_number)` tuple.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "release_builds")]
pub(crate) struct Model {
    /// Row identifier.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// Target platform (`ios`, `mac`, or `server`).
    pub(crate) platform: String,
    /// Canonical lowercase repository slug (`owner/repo`).
    pub(crate) repo: String,
    /// Build number or identifier string.
    pub(crate) build_number: String,
    /// Optional marketing version string.
    pub(crate) version: Option<String>,
    /// Built commit SHA (40 lowercase hex chars).
    pub(crate) commit_sha: String,
    /// Optional parent/previous release commit SHA.
    pub(crate) parent_commit_sha: Option<String>,
    /// Optional git release tag.
    pub(crate) release_tag: Option<String>,
    /// Publication timestamp in Unix epoch milliseconds.
    pub(crate) published_at_ms: i64,
    /// Source identifier (for example `ci_release`, `owner_manual`, or `github_release:jisr`).
    pub(crate) source: String,
}

impl ActiveModelBehavior for ActiveModel {}
