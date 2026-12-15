//! `message_hops`: which Agent wrote a message, and its hop count for the loop guard.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One Agent-written message.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "message_hops")]
pub(crate) struct Model {
    /// The message.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) message_id: i64,
    /// The Agent that wrote it.
    pub(crate) agent: String,
    /// One more than the hop of the newest message it answered.
    pub(crate) hop: i32,
}

impl ActiveModelBehavior for ActiveModel {}
