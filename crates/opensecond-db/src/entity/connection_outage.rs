//! `connection_outages`: each connection the server last saw out, and its Needs-you task.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One connection that is out.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "connection_outages")]
pub(crate) struct Model {
    /// The connection.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) connection_id: String,
    /// `auth_expired`, `paused` or `down`.
    pub(crate) reason: String,
    /// Its name when it went out.
    pub(crate) label: String,
    /// When it went out (epoch millis).
    pub(crate) since_ms: i64,
    /// Its Needs-you task, for a sign-in that expired.
    pub(crate) alert_task: Option<i64>,
    /// Its alert Thread room (`rooms.id`), when linked.
    pub(crate) alert_thread_id: Option<i64>,
    /// That task is out of sight while the owner's snooze lasts (0 or 1).
    pub(crate) alert_snoozed: i32,
}

impl ActiveModelBehavior for ActiveModel {}
