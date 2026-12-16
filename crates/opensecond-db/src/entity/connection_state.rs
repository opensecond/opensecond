//! `connection_states`: the lifecycle of connections whose own subsystem keeps none (ADR 0046).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One connection's lifecycle.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "connection_states")]
pub(crate) struct Model {
    /// The connection.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) connection_id: String,
    /// The owner's name for it.
    pub(crate) label: Option<String>,
    /// When it was paused (epoch millis).
    pub(crate) paused_at: Option<i64>,
    /// Who paused it.
    pub(crate) paused_by: Option<String>,
    /// Its Needs-you item is snoozed until then (epoch millis).
    pub(crate) snoozed_until: Option<i64>,
    /// What it may read, as JSON.
    pub(crate) scope: Option<String>,
    /// When it last changed (epoch millis).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
