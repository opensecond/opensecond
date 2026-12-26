// License: PolyForm-Noncommercial-1.0.0

//! `work_item_assignments`: multi-principal role assignments per work item (`<= 1` `lead`).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One role assignment linking a human or agent principal to a work item.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "work_item_assignments")]
pub(crate) struct Model {
    /// Assignment row identifier.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// Work item thread identifier (`rooms.id`).
    pub(crate) thread_id: i64,
    /// Principal kind (`human` or `agent`).
    pub(crate) principal_kind: String,
    /// Configured agent identifier (`Some` iff `principal_kind == "agent"`).
    pub(crate) agent_id: Option<String>,
    /// Assignment role (`lead`, `contributor`, `reviewer`, `approver`).
    pub(crate) role: String,
    /// Optional actor label that created or updated the assignment.
    pub(crate) assigned_by: Option<String>,
    /// Assignment timestamp in epoch milliseconds.
    pub(crate) assigned_at_ms: i64,
}

impl ActiveModelBehavior for ActiveModel {}
