//! `space_bindings`: the `opensecond-rebac` tuples binding a connection to a Space (ADR 0046).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One tuple: `<object>#space@space:<space_id>`.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "space_bindings")]
pub(crate) struct Model {
    /// The bound object (`connection:chrome:3`).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) object: String,
    /// The Space it is usable from.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) space_id: i64,
    /// When it was bound (epoch millis).
    pub(crate) created_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
