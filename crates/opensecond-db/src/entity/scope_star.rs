//! `scope_stars`: each user's starred Scopes.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One starred Scope.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "scope_stars")]
pub(crate) struct Model {
    /// Whose star.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) user: String,
    /// The Scope (a room).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) scope_id: i64,
    /// When it was starred (epoch millis); stars list in this order.
    pub(crate) starred_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
