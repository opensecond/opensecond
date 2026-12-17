//! `inbound_mcp_clients`: one revocable grant per outside AI client of `/mcp/external`
//! (ADR 0046).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One client's grant.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "inbound_mcp_clients")]
pub(crate) struct Model {
    /// Its id.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// The owner's name for the client.
    pub(crate) name: String,
    /// Its public id, as the ledger's `inbound_client` names it.
    #[sea_orm(unique)]
    pub(crate) client_id: String,
    /// The Spaces it may act in, a JSON array of ids.
    pub(crate) space_ids_json: String,
    /// What it may do, a JSON array of scopes.
    pub(crate) scopes_json: String,
    /// The SHA-256 of its bearer token, hex; never the token.
    #[sea_orm(unique)]
    pub(crate) token_hash: String,
    /// When it was made (epoch millis).
    pub(crate) created_at_ms: i64,
    /// When it last called (epoch millis).
    pub(crate) last_used_at_ms: Option<i64>,
    /// When the owner revoked it (epoch millis).
    pub(crate) revoked_at_ms: Option<i64>,
}

impl ActiveModelBehavior for ActiveModel {}
