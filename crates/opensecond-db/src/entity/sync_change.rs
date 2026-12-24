//! `sync_changes`: bounded monotonic change log backing cursor-based delta sync.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One row in `sync_changes`.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "sync_changes")]
pub(crate) struct Model {
    /// Strictly monotonic change sequence number.
    #[sea_orm(primary_key)]
    pub(crate) seq: i64,
    /// Entity family (`space`, `room`, `agent`, `room_member`, `message`, `thread`, `approval`, `entity_cache`).
    pub(crate) entity_kind: String,
    /// Stable entity identifier within `entity_kind`.
    pub(crate) entity_id: String,
    /// Associated room id, when room-scoped.
    pub(crate) room_id: Option<i64>,
    /// Associated Space id, when Space-scoped.
    pub(crate) space_id: Option<i64>,
    /// Operation (`upsert` or `delete`).
    pub(crate) op: String,
    /// Optional lightweight JSON payload hint for fast replay.
    pub(crate) payload_json: Option<String>,
    /// Unix epoch milliseconds when the mutation committed.
    pub(crate) created_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
