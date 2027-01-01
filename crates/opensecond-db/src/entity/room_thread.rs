//! `room_threads`: Core 1:1 execution, DRI, fence, settlement, and delegation metadata for
//! bounded Thread rooms (`rooms.id`).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// Core bounded-thread metadata row keyed 1:1 on `rooms.id`.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "room_threads")]
pub(crate) struct Model {
    /// Its Thread room (`rooms.id`).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) room_id: i64,
    /// Explicit DRI assignee kind (`human` or `agent`).
    pub(crate) assignee_kind: String,
    /// Assigned Agent id (`Some` iff `assignee_kind == "agent"`).
    pub(crate) assignee_agent_id: Option<String>,
    /// Monotonic lease fence token (`>= 1`).
    pub(crate) fence_token: i64,
    /// When this bounded Thread was settled/done (epoch ms); `None` while open.
    pub(crate) settled_at: Option<i64>,
    /// Agent that delegated this Thread, when delegated.
    pub(crate) delegated_by_agent_id: Option<String>,
    /// Root bounded Thread room id for subtree accounting.
    pub(crate) root_thread_id: Option<i64>,
    /// Delegation nesting depth (`0..=4`).
    pub(crate) delegation_depth: i32,
    /// Optional 8-state delegation lifecycle state.
    pub(crate) delegation_state: Option<String>,
    /// Optional parallel fan-out group id.
    pub(crate) fanout_group_id: Option<String>,
    /// Rollup delivery policy (`on_all_siblings_terminal`, `on_each_terminal`, `manual`).
    pub(crate) rollup_policy: String,
    /// Per-child rollup notification timestamp for `on_each_terminal` idempotency.
    pub(crate) child_rollup_notified_at: Option<i64>,
    /// Optional allocated execution budget in USD cents.
    pub(crate) budget_allocated_cents: Option<i64>,
    /// Accumulated execution spend in USD cents.
    pub(crate) budget_spent_cents: i64,
    /// Last modification timestamp (epoch ms).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
