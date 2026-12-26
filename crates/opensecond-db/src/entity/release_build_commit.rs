// License: PolyForm-Noncommercial-1.0.0

//! `release_build_commits`: commit SHAs included in a recorded [`super::release_build`] row.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// Maps one lowercase 40-hex commit SHA to a `release_builds.id` row.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "release_build_commits")]
pub(crate) struct Model {
    /// Owning `release_builds.id` row.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) build_id: i64,
    /// Included commit SHA (40 lowercase hex chars).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) commit_sha: String,
}

impl ActiveModelBehavior for ActiveModel {}
