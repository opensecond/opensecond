//! `sync_metadata`: single-row retention floor and schema epoch for delta sync.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// Singleton row (`id = 1`) in `sync_metadata`.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "sync_metadata")]
pub(crate) struct Model {
    /// Always `1`.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) id: i64,
    /// Highest pruned `sync_changes.seq`; cursors strictly below this trigger `reset: true`.
    pub(crate) min_retained_seq: i64,
    /// Current sync schema epoch identifier.
    pub(crate) schema_epoch: String,
    /// Unix epoch milliseconds when metadata last changed.
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
