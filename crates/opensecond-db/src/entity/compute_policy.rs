//! `compute_policies`: ordered cross-provider fallback chains.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One configured compute fallback policy.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "compute_policies")]
pub(crate) struct Model {
    /// Stable policy identifier.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) id: String,
    /// Human-readable policy label.
    pub(crate) label: String,
    /// JSON list of ordered `PolicyTier` entries.
    pub(crate) tiers_json: String,
    /// Maximum cooldown backoff ceiling in milliseconds.
    pub(crate) max_cooldown_ms: i64,
    /// Whether turns may cross incompatible `continuation_family` drivers.
    pub(crate) allow_cross_provider_handoff: bool,
    /// Creation timestamp (epoch millis).
    pub(crate) created_at: i64,
    /// Last update timestamp (epoch millis).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
