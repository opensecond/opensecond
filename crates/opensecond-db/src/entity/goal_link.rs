//! `goal_links`: a goal's links to the Spaces, Channels and task subtrees whose finished work
//! counts toward it.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One link.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "goal_links")]
pub(crate) struct Model {
    /// The goal.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) goal_id: i64,
    /// `space`, `channel`, `task` or `thread`.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) target_kind: String,
    /// The Space's, Channel's, task's or thread's id, as text.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) target_id: String,
    /// Its Thread room (`rooms.id`), when linked to a task or thread.
    pub(crate) thread_id: Option<i64>,
    /// When it was linked (epoch millis).
    pub(crate) created_at_ms: i64,
}

impl ActiveModelBehavior for ActiveModel {}
