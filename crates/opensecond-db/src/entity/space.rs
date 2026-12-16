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
    /// Its short name in links and filters (`work`), when it has one.
    pub(crate) slug: Option<String>,
    /// What it is for, in the owner's words.
    pub(crate) description: Option<String>,
    /// Its colour, `#rrggbb`.
    pub(crate) accent: Option<String>,
    /// The model its rooms start on, when it names one.
    #[sea_orm(column_name = "default_model")]
    pub(crate) start_on: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}
