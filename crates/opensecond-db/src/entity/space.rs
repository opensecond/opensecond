//! `spaces`: the containers for people, agents and conversations (ADR 0045).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One Space.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "spaces")]
pub(crate) struct Model {
    /// Its id (1 is the Personal Space).
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// Its name.
    pub(crate) name: String,
    /// What it is for (`personal`, `shared` or `agent`).
    pub(crate) kind: String,
    /// Its home Channel's room, if it has one (Main for the Personal Space).
    pub(crate) home_room_id: Option<i64>,
    /// When it was made (epoch millis).
    pub(crate) created_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
