//! `message_blocks`: structured interactive cards attached to chat messages, ordered by
//! `position`.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes async methods that need no await for an entity without relations"
)]

use sea_orm::entity::prelude::*;

/// One persisted structured block attached to a chat message.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "message_blocks")]
pub(crate) struct Model {
    /// Row id.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// Owning message (`messages.id`, `ON DELETE CASCADE`).
    pub(crate) message_id: i64,
    /// Zero-based ordering within the owning message.
    pub(crate) position: i32,
    /// Discriminator (`"first_steps"`, `"connect_apps"`, ...).
    pub(crate) kind: String,
    /// Serialized JSON payload for `kind`.
    pub(crate) payload_json: String,
    /// Creation time in Unix milliseconds.
    pub(crate) created_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
