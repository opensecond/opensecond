//! `thread_delegation_groups`: parallel fan-out group header with 2-phase transactional outbox columns.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]
#![expect(
    dead_code,
    reason = "schema entity added with the PR 1 migration; consumed by the delegation engine"
)]

use sea_orm::entity::prelude::*;

/// A parallel delegation fan-out group.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "thread_delegation_groups")]
pub(crate) struct Model {
    /// Group identifier.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) id: String,
    /// Parent bounded Thread room (`rooms.id`).
    pub(crate) parent_thread_id: i64,
    /// Agent that initiated the delegation batch.
    pub(crate) delegated_by_agent_id: String,
    /// `on_all_siblings_terminal`, `on_each_terminal`, or `manual`.
    pub(crate) rollup_policy: String,
    /// `cancel_dependents` or `block_dependents`.
    pub(crate) dependency_failure_policy: String,
    /// Whether the first failure cancels remaining siblings.
    pub(crate) fail_fast: bool,
    /// Number of child Threads in this fan-out batch (`1..=12`).
    pub(crate) expected_count: i32,
    /// Optional concise group title.
    pub(crate) summary_title: Option<String>,
    /// Total reserved budget hold in USD cents.
    pub(crate) total_reserved_cents: i64,
    /// Phase-1 CAS timestamp claiming rollup delivery.
    pub(crate) rollup_claimed_at: Option<i64>,
    /// Rollup `messages.id` posted into the parent Thread.
    pub(crate) rollup_message_id: Option<i64>,
    /// Phase-2 ack timestamp stamped once the parent turn claims its slot.
    pub(crate) rollup_wake_acked_at: Option<i64>,
    /// Creation timestamp (epoch ms).
    pub(crate) created_at: i64,
    /// Closure timestamp (epoch ms).
    pub(crate) closed_at: Option<i64>,
}

impl ActiveModelBehavior for ActiveModel {}
