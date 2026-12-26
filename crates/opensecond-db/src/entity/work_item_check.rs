// License: PolyForm-Noncommercial-1.0.0

//! `work_item_checks`: Definition-of-Done (`DoD`) checks gating completion of a work item.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One Definition-of-Done check row attached to a work item.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "work_item_checks")]
pub(crate) struct Model {
    /// Check row identifier.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// Work item thread identifier (`rooms.id`).
    pub(crate) thread_id: i64,
    /// Check kind (`children_done`, `pr_merged`, `ci_green`, `owner_accepted`, `artifact_attached`, `custom`).
    pub(crate) kind: String,
    /// Short human-readable check label.
    pub(crate) label: String,
    /// Optional external binding reference (for example `github:owner/repo#42`).
    pub(crate) target_ref: Option<String>,
    /// Whether this check gates `done`.
    pub(crate) required: bool,
    /// Current evaluation status (`pending`, `passed`, `failed`, `waived`).
    pub(crate) status: String,
    /// Optional linked evidence row that satisfied this check.
    pub(crate) satisfied_by_evidence_id: Option<i64>,
    /// Actor kind that satisfied or waived this check (`human`, `agent`, `plugin`, `system`).
    pub(crate) satisfied_by_actor_kind: Option<String>,
    /// Actor identifier that satisfied or waived this check.
    pub(crate) satisfied_by_actor_id: Option<String>,
    /// Satisfaction or waiver timestamp in epoch milliseconds.
    pub(crate) satisfied_at_ms: Option<i64>,
    /// Mandatory reason recorded when a required check is waived.
    pub(crate) waive_reason: Option<String>,
    /// Creation timestamp in epoch milliseconds.
    pub(crate) created_at_ms: i64,
    /// Last update timestamp in epoch milliseconds.
    pub(crate) updated_at_ms: i64,
}

impl ActiveModelBehavior for ActiveModel {}
