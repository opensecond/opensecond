//! `space_compute_grants`: explicit `(space_id, device, instance_id)` compute grants.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One explicit Space compute grant.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "space_compute_grants")]
pub(crate) struct Model {
    /// Space identifier holding the grant.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) space_id: i64,
    /// Runner or server device name.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) device: String,
    /// Provider instance identifier on `device`.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) instance_id: String,
    /// Creation timestamp (epoch millis).
    pub(crate) created_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
