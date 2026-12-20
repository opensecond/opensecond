//! `connector_routing_rules`: per-connector multi-account selection rules.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One connector's multi-account routing policy.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "connector_routing_rules")]
pub(crate) struct Model {
    /// Connector slug (e.g. `gmail`, `outlook`, `slack`).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) connector: String,
    /// JSON array of ordered connection IDs (index 0 is default).
    pub(crate) priority_order: String,
    /// Reply from the account that received the original message (`1` = true, `0` = false).
    pub(crate) reply_uses_original: bool,
    /// JSON object mapping project/channel/space keys to connection IDs.
    pub(crate) project_defaults: String,
    /// Fallback when uncertain: `ask` or `default`.
    pub(crate) when_unsure: String,
    /// When it last changed (epoch millis).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
