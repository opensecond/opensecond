//! `external_connections`: people from outside a Space let into one of its Scopes.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One external person in one Scope.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "external_connections")]
pub(crate) struct Model {
    /// Its id.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// The Space they are outside of.
    pub(crate) space_id: i64,
    /// The Scope (a room) they are in.
    pub(crate) scope_id: i64,
    /// How to reach them.
    pub(crate) address: String,
    /// Their name, when known.
    pub(crate) name: Option<String>,
    /// `member` or `thread_guest`.
    pub(crate) role: String,
    /// Who invited them.
    pub(crate) invited_by: Option<String>,
    /// When (epoch millis).
    pub(crate) created_at: i64,
    /// When it was taken back (epoch millis).
    pub(crate) revoked_at: Option<i64>,
}

impl ActiveModelBehavior for ActiveModel {}
