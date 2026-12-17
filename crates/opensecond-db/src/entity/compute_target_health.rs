//! `compute_target_health`: fleet-wide quota and cooldown hysteresis state ledger.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// Persisted `AccountHealthState` for one `(device, instance_id)` compute target.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "compute_target_health")]
pub(crate) struct Model {
    /// Runner or server device name.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) device: String,
    /// Provider instance identifier on `device`.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) instance_id: String,
    /// Serialized `AccountHealthState` JSON.
    pub(crate) health_json: String,
    /// Last update timestamp (epoch millis).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
