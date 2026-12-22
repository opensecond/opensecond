//! `execution_budget_reservations`: USD LLM execution and delegation holds (separate from `agent_spend`).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]
#![expect(
    dead_code,
    reason = "schema entity added with the PR 1 migration; consumed by the delegation budget ledger"
)]

use sea_orm::entity::prelude::*;

/// One USD execution or delegation budget reservation.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "execution_budget_reservations")]
pub(crate) struct Model {
    /// Reservation identifier.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) id: String,
    /// Executing or holding Agent principal.
    pub(crate) agent_id: String,
    /// Optional Thread room (`rooms.id`, `ON DELETE SET NULL` to preserve audit history).
    pub(crate) thread_id: Option<i64>,
    /// Optional run id (`runs.id`).
    pub(crate) run_id: Option<i64>,
    /// `execution_turn` or `delegation_hold`.
    pub(crate) kind: String,
    /// Billing month (`YYYY-MM`).
    pub(crate) period_month: String,
    /// Reserved upper-bound cents.
    pub(crate) reserved_cents: i64,
    /// Settled actual cents.
    pub(crate) settled_cents: i64,
    /// `reserved`, `settled`, or `released`.
    pub(crate) state: String,
    /// Fence token active when the reservation was created.
    pub(crate) fence_token: i64,
    /// Creation timestamp (epoch ms).
    pub(crate) created_at: i64,
    /// Last update timestamp (epoch ms).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
