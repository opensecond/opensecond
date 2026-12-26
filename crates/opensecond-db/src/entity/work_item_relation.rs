// License: PolyForm-Noncommercial-1.0.0

//! `work_item_relations`: directed typed edges between work items.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One directed relation edge linking two work items.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "work_item_relations")]
pub(crate) struct Model {
    /// Relation row identifier.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// Source work item thread identifier (`rooms.id`).
    pub(crate) from_thread_id: i64,
    /// Target work item thread identifier (`rooms.id`).
    pub(crate) to_thread_id: i64,
    /// Relation kind (`blocks`, `depends_on`, `regression_of`, `duplicates`, `relates_to`).
    pub(crate) kind: String,
    /// Optional handoff or context note.
    pub(crate) note: Option<String>,
    /// Actor label that created the relation.
    pub(crate) created_by: String,
    /// Creation timestamp in epoch milliseconds.
    pub(crate) created_at_ms: i64,
}

impl ActiveModelBehavior for ActiveModel {}
