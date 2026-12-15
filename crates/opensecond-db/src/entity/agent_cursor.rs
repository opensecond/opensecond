//! `agent_cursors`: the last message each Agent's session was shown in each Scope.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One Agent's read cursor in one Scope.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "agent_cursors")]
pub(crate) struct Model {
    /// The Scope (a room).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) scope_id: i64,
    /// The Agent's id.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) agent: String,
    /// The newest message its session has been shown there.
    pub(crate) last_seen_msg_id: i64,
    /// When it last moved (epoch millis).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
