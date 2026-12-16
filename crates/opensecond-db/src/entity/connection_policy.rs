//! `connection_policies`: a connection's scoped policy rule per action group (ADR 0046).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One connection's rule for one action group.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "connection_policies")]
pub(crate) struct Model {
    /// The connection.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) connection_id: String,
    /// The action group (`read`, `change`, `send`, `pay`).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) action_group: String,
    /// `allow`, `ask` or `never`.
    pub(crate) policy: String,
    /// The serialized `opensecond-capability` scoped rule.
    pub(crate) rule: String,
    /// When it last changed (epoch millis).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
