//! `space_compute_configs`: per-Space chat policy and stateless worker profile bindings.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// Per-Space compute configuration.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "space_compute_configs")]
pub(crate) struct Model {
    /// Space identifier.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) space_id: i64,
    /// Optional default chat policy id.
    pub(crate) default_chat_policy_id: Option<String>,
    /// JSON map of `WorkerProfile` -> `ComputePolicy` id.
    pub(crate) worker_policies_json: String,
    /// Whether grants for this Space are explicitly configured.
    pub(crate) explicit_grants: bool,
    /// Last update timestamp (epoch millis).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
