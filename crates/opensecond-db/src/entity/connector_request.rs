//! `connector_requests`: a requested app or MCP server (ADR 0046).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One request.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "connector_requests")]
pub(crate) struct Model {
    /// Its id.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// What it is called.
    pub(crate) name: String,
    /// Where it lives (its site, or its MCP endpoint).
    pub(crate) url: Option<String>,
    /// Intended use or details.
    pub(crate) notes: Option<String>,
    /// The catalog category it would go in.
    pub(crate) category: Option<String>,
    /// `requested`, `planned`, `available` or `declined`.
    pub(crate) status: String,
    /// When it was asked for (epoch millis).
    pub(crate) created_at_ms: i64,
    /// When it last changed (epoch millis).
    pub(crate) updated_at_ms: i64,
}

impl ActiveModelBehavior for ActiveModel {}
