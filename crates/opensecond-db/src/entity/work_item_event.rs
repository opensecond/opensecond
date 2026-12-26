// License: PolyForm-Noncommercial-1.0.0

//! `work_item_events`: append-only structured audit log for work-item lifecycle transitions.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One immutable audit event appended for a work item.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "work_item_events")]
pub(crate) struct Model {
    /// Event row identifier.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// Work item thread identifier (`rooms.id`).
    pub(crate) thread_id: i64,
    /// Structured event kind.
    pub(crate) kind: String,
    /// Prior lifecycle stage, when applicable.
    pub(crate) from_status: Option<String>,
    /// Resulting lifecycle stage, when applicable.
    pub(crate) to_status: Option<String>,
    /// Actor kind (`human`, `agent`, `plugin`, `system`).
    pub(crate) actor_kind: String,
    /// Optional actor identifier.
    pub(crate) actor_id: Option<String>,
    /// Optional human-readable reason.
    pub(crate) reason: Option<String>,
    /// Optional linked evidence row identifier.
    pub(crate) evidence_id: Option<i64>,
    /// Structured event payload JSON.
    pub(crate) payload_json: String,
    /// Optional deduplication key ensuring idempotent event replay.
    #[sea_orm(unique)]
    pub(crate) idempotency_key: Option<String>,
    /// Event timestamp in epoch milliseconds.
    pub(crate) at_ms: i64,
}

impl ActiveModelBehavior for ActiveModel {}
