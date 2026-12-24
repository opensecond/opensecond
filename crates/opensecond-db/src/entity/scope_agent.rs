//! `scope_agents`: a Scope's roster of Agents (ADR 0045 Section 4).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One Agent in one Scope.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "scope_agents")]
pub(crate) struct Model {
    /// The Scope (a room).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) scope_id: i64,
    /// The Agent's id.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) agent: String,
    /// `active`, `listen` or `mention`.
    pub(crate) mode: String,
    /// `per_channel` or `per_agent`.
    pub(crate) lane_policy: String,
    /// `member`, `thread_guest`, or `channel_guest`.
    pub(crate) role: String,
    /// Who added it.
    pub(crate) added_by: Option<String>,
    /// When (epoch millis).
    pub(crate) added_at: i64,
    /// Whether this member may read messages sent before joining.
    pub(crate) share_past_messages: bool,
    /// Message id cutoff captured on join when `share_past_messages` is false.
    pub(crate) history_cutoff_message_id: Option<i64>,
}

impl ActiveModelBehavior for ActiveModel {}
