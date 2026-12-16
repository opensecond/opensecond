//! `action_ledger`: one append-only row per connection gate decision (ADR 0046).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One decision.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "action_ledger")]
pub(crate) struct Model {
    /// Its id.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// When (epoch millis).
    pub(crate) at_ms: i64,
    /// The connection.
    pub(crate) connection_id: String,
    /// `app`, `mcp`, `ai` or `device`.
    pub(crate) kind: String,
    /// The action group.
    pub(crate) action_group: String,
    /// The tool called.
    pub(crate) tool: String,
    /// The calling Scope's Space.
    pub(crate) space_id: String,
    /// The calling Scope.
    pub(crate) scope_id: Option<String>,
    /// The task it was for.
    pub(crate) task_id: Option<String>,
    /// The Agent that called.
    pub(crate) agent_id: String,
    /// The outside client, for inbound calls.
    pub(crate) inbound_client: Option<String>,
    /// What the gate decided.
    pub(crate) decision: String,
    /// The approval it used.
    pub(crate) approval_id: Option<String>,
    /// It went through under the owner's standing OK.
    pub(crate) standing_ok: bool,
    /// It acted in the owner's name.
    pub(crate) as_owner: bool,
    /// How the call ended (`ok`, `error`).
    pub(crate) outcome: Option<String>,
    /// The error, when it ended in one.
    pub(crate) error: Option<String>,
    /// The SHA-256 of the call's canonical payload.
    pub(crate) payload_digest: Option<Vec<u8>>,
}

impl ActiveModelBehavior for ActiveModel {}
