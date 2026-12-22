//! `dependency_links`: which task, plan step or routine needs which connection (ADR 0046).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One subject's need of one connection's capability.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "dependency_links")]
pub(crate) struct Model {
    /// `task`, `thread`, `plan_step` or `routine`.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) subject_kind: String,
    /// The subject's id (`42`, `42:3`, `morning_brief`).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) subject_id: String,
    /// The connection.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) connection_id: String,
    /// An action group or a plugin capability (`read`, `read_calendar`).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) capability: String,
    /// `declared` or `observed`.
    pub(crate) origin: String,
    /// Its Thread room (`rooms.id`), when linked to a task, thread or plan step.
    pub(crate) thread_id: Option<i64>,
    /// When it was first recorded (epoch millis).
    pub(crate) created_at_ms: i64,
    /// When a call last used it (epoch millis).
    pub(crate) last_used_at_ms: Option<i64>,
}

impl ActiveModelBehavior for ActiveModel {}
