//! `agent_brains`: persistent compute bindings for Team Lead agents.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One agent's persistent Brain configuration.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "agent_brains")]
pub(crate) struct Model {
    /// Agent identifier (`"main"`, etc.).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) agent_id: String,
    /// Optional serialized `ComputeTarget` JSON.
    pub(crate) primary_json: Option<String>,
    /// Optional fallback `ComputePolicy` id.
    pub(crate) policy_id: Option<String>,
    /// Serialized driver options JSON map.
    pub(crate) options_json: String,
    /// Optional `RuntimeMode` word (`supervised`, `auto-edits`, `auto`, `full`).
    pub(crate) mode: Option<String>,
    /// Last update timestamp (epoch millis).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
