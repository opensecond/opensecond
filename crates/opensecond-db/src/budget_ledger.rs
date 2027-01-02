//! USD LLM execution and delegation budget ledger (`execution_budget_reservations`).
//!
//! Tracks ONLY USD LLM compute turns (`execution_turn`) and delegation holds (`delegation_hold`).
//! Multi-currency external payment approvals remain exclusively on `agent_spend`.
//!
//! Accounting guarantees:
//! - Pre-turn reservations run inside `BEGIN IMMEDIATE` against remaining headroom.
//! - Post-turn settlement uses CAS (`WHERE id = ? AND state = 'reserved'`) to guarantee exact
//!   single settlement.
//! - **Leaf-only Agent spend:** `configured_agents.budget_spent_cents` increments **only** on the
//!   executing leaf Agent (`reservation.agent_id`), avoiding 2× manager double-counting under
//!   `opensecond_core::supervise::compute_budget_summaries`.
//! - **Thread parent rollup:** `room_threads.budget_spent_cents` increments on the executing Thread
//!   and every ancestor along `rooms.parent`.
//! - A child Thread's `delegation_hold` reserves headroom on the **parent** Thread's allocation,
//!   not on top of the child's own `budget_allocated_cents` when computing child turn headroom.

use std::collections::BTreeSet;

use jiff::Timestamp;
use opensecond_core::RoomId;
use opensecond_core::agents::AgentId;
use opensecond_core::delegation::{
    DelegationRefusal, ReservationState, check_budget_headroom, refund_hold, settle_hold,
};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    DatabaseTransaction, EntityTrait, ExprTrait as _, QueryFilter, QueryOrder, QuerySelect,
};

use crate::entity::{configured_agent, execution_budget_reservation, room, room_thread};
use crate::time::{instant, millis};
use crate::{DbError, begin_write};

/// Reservation kind stored in `execution_budget_reservations.kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReservationKind {
    /// Pre-turn reservation for one executing LLM/worker/runner turn.
    ExecutionTurn,
    /// Allocation hold created when delegating budget to a child Thread.
    DelegationHold,
}

impl ReservationKind {
    /// Canonical snake-case storage word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExecutionTurn => "execution_turn",
            Self::DelegationHold => "delegation_hold",
        }
    }

    /// Parses a canonical snake-case storage word.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "execution_turn" => Some(Self::ExecutionTurn),
            "delegation_hold" => Some(Self::DelegationHold),
            _ => None,
        }
    }
}

/// Request to reserve USD execution budget before running a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReserveTurnRequest {
    /// Unique reservation identifier.
    pub id: String,
    /// Executing leaf Agent id.
    pub agent_id: AgentId,
    /// Optional bounded Thread room id.
    pub thread_id: Option<RoomId>,
    /// Optional run id (`runs.id`).
    pub run_id: Option<i64>,
    /// Estimated upper-bound cost in USD cents.
    pub estimated_cents: u64,
    /// Fence token active when the reservation was taken (`>= 1`).
    pub fence_token: u64,
}

/// Stored row from `execution_budget_reservations`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredBudgetReservation {
    /// Reservation identifier.
    pub id: String,
    /// Agent id.
    pub agent_id: AgentId,
    /// Optional Thread room id.
    pub thread_id: Option<RoomId>,
    /// Optional run id.
    pub run_id: Option<i64>,
    /// `execution_turn` or `delegation_hold`.
    pub kind: ReservationKind,
    /// Billing month (`YYYY-MM`, UTC).
    pub period_month: String,
    /// Reserved USD cents.
    pub reserved_cents: u64,
    /// Settled USD cents.
    pub settled_cents: u64,
    /// Reservation lifecycle state.
    pub state: ReservationState,
    /// Bound fence token.
    pub fence_token: u64,
    /// Creation time.
    pub created_at: Timestamp,
    /// Last update time.
    pub updated_at: Timestamp,
}

/// Outcome returned after settling an active reservation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettledBudgetReservation {
    /// Reservation identifier.
    pub id: String,
    /// Executing leaf Agent id.
    pub agent_id: AgentId,
    /// Optional Thread room id.
    pub thread_id: Option<RoomId>,
    /// Originally reserved cents.
    pub reserved_cents: u64,
    /// Actual settled cents.
    pub settled_cents: u64,
    /// Refunded headroom cents (`reserved - actual` when `actual <= reserved`, else `0`).
    pub refunded_cents: u64,
    /// Spend beyond the reservation (`actual - reserved` when `actual > reserved`, else `0`).
    pub overage_cents: u64,
    /// Updated leaf Agent accumulated spend in USD cents.
    pub agent_spent_cents: u64,
    /// Leaf Agent budget cap, when configured.
    pub agent_limit_cents: Option<u64>,
    /// Updated Thread accumulated spend (when `thread_id` was set).
    pub thread_spent_cents: Option<u64>,
    /// Thread budget allocation (when `thread_id` was set and allocated).
    pub thread_allocated_cents: Option<u64>,
    /// All Thread room ids whose `budget_spent_cents` incremented (child -> ancestors).
    pub rolled_up_threads: Vec<RoomId>,
}

/// Outcome returned after releasing/refunding an active reservation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleasedBudgetReservation {
    /// Reservation identifier.
    pub id: String,
    /// Agent id.
    pub agent_id: AgentId,
    /// Optional Thread room id.
    pub thread_id: Option<RoomId>,
    /// Refunded USD cents.
    pub refunded_cents: u64,
}

/// Current USD budget snapshot for an Agent and optional bounded Thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredBudgetSnapshot {
    /// Current billing month (`YYYY-MM`, UTC).
    pub period_month: String,
    /// Optional Agent USD budget limit.
    pub agent_limit_cents: Option<u64>,
    /// Accumulated leaf Agent spend in USD cents.
    pub agent_spent_cents: u64,
    /// Active `execution_turn` holds for this Agent in `period_month`.
    pub agent_active_reserved_cents: u64,
    /// Optional Thread USD budget allocation.
    pub thread_allocated_cents: Option<u64>,
    /// Accumulated Thread spend (including rolled-up children).
    pub thread_spent_cents: u64,
    /// Active `execution_turn` holds on this Thread.
    pub thread_active_turn_reserved_cents: u64,
    /// Active `delegation_hold` rows on direct children of this Thread.
    pub thread_child_delegation_holds_cents: u64,
}

/// Errors returned by [`BudgetLedgerStore`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BudgetLedgerError {
    /// Agent does not exist.
    #[error("agent '{0}' not found")]
    AgentNotFound(String),
    /// Bounded Thread does not exist in `room_threads`.
    #[error("thread-{0} not found")]
    ThreadNotFound(i64),
    /// Reservation row does not exist.
    #[error("budget reservation '{0}' not found")]
    NotFound(String),
    /// Reservation was already settled or released.
    #[error("budget reservation '{0}' is no longer active")]
    AlreadyFinalized(String),
    /// Estimated spend exceeds remaining Agent or Thread headroom.
    #[error(transparent)]
    Exceeded(#[from] DelegationRefusal),
    /// Underlying database error.
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sea_orm::DbErr> for BudgetLedgerError {
    fn from(err: sea_orm::DbErr) -> Self {
        Self::Db(DbError::Query(err))
    }
}

/// Formats `now` as UTC `YYYY-MM`.
#[must_use]
pub fn period_month(now: Timestamp) -> String {
    let text = now.to_string();
    text.get(..7).unwrap_or("1970-01").to_owned()
}

/// Database store for USD LLM execution and delegation budget reservations.
#[derive(Clone, Debug)]
pub struct BudgetLedgerStore {
    conn: DatabaseConnection,
}

impl BudgetLedgerStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Atomically checks headroom and inserts an `execution_turn` reservation.
    ///
    /// # Errors
    ///
    /// [`BudgetLedgerError`] when the Agent/Thread is missing, budget headroom is insufficient,
    /// or SQLite fails.
    pub async fn reserve_turn(
        &self,
        req: ReserveTurnRequest,
        now: Timestamp,
    ) -> Result<StoredBudgetReservation, BudgetLedgerError> {
        let txn = begin_write(&self.conn).await?;
        let month = period_month(now);

        let agent = configured_agent::Entity::find_by_id(req.agent_id.as_str())
            .one(&txn)
            .await
            .map_err(DbError::Query)?
            .ok_or_else(|| BudgetLedgerError::AgentNotFound(req.agent_id.as_str().to_owned()))?;
        let agent_limit = agent.budget_limit_cents.and_then(|v| u64::try_from(v).ok());
        let agent_spent = u64::try_from(agent.budget_spent_cents).unwrap_or(0);
        let agent_reserved =
            sum_active_agent_turn_holds(&txn, req.agent_id.as_str(), &month).await?;
        check_budget_headroom(
            agent_limit,
            agent_spent,
            agent_reserved,
            req.estimated_cents,
            "agent",
        )?;

        if let Some(tid) = req.thread_id {
            let rt = room_thread::Entity::find_by_id(tid.get())
                .one(&txn)
                .await
                .map_err(DbError::Query)?
                .ok_or(BudgetLedgerError::ThreadNotFound(tid.get()))?;
            let thread_alloc = rt
                .budget_allocated_cents
                .and_then(|v| u64::try_from(v).ok());
            let thread_spent = u64::try_from(rt.budget_spent_cents).unwrap_or(0);
            let thread_turn_reserved = sum_active_thread_turn_holds(&txn, tid).await?;
            check_budget_headroom(
                thread_alloc,
                thread_spent,
                thread_turn_reserved,
                req.estimated_cents,
                "thread",
            )?;
        }

        let ts = millis(now);
        let inserted = execution_budget_reservation::ActiveModel {
            id: Set(req.id),
            agent_id: Set(req.agent_id.as_str().to_owned()),
            thread_id: Set(req.thread_id.map(RoomId::get)),
            run_id: Set(req.run_id),
            kind: Set(ReservationKind::ExecutionTurn.as_str().to_owned()),
            period_month: Set(month),
            reserved_cents: Set(to_i64_saturating(req.estimated_cents)),
            settled_cents: Set(0),
            state: Set(ReservationState::Reserved.as_str().to_owned()),
            fence_token: Set(to_i64_saturating(Ord::max(req.fence_token, 1))),
            created_at: Set(ts),
            updated_at: Set(ts),
        }
        .insert(&txn)
        .await
        .map_err(DbError::Query)?;
        txn.commit().await.map_err(DbError::Query)?;
        from_row(inserted).map_err(BudgetLedgerError::Db)
    }

    /// Settles an active reservation with exact `actual_cents`, crediting **only** the executing
    /// leaf Agent's `configured_agents.budget_spent_cents` and rolling `room_threads.budget_spent_cents`
    /// up `rooms.parent`.
    ///
    /// # Errors
    ///
    /// [`BudgetLedgerError`] if the reservation does not exist, is already finalized, or SQLite
    /// fails.
    #[expect(
        clippy::too_many_lines,
        reason = "atomic CAS settlement, leaf-only agent spend, and parent thread rollup run in one txn"
    )]
    pub async fn settle_reservation(
        &self,
        reservation_id: &str,
        actual_cents: u64,
        now: Timestamp,
    ) -> Result<SettledBudgetReservation, BudgetLedgerError> {
        let txn = begin_write(&self.conn).await?;
        let row = execution_budget_reservation::Entity::find_by_id(reservation_id)
            .one(&txn)
            .await
            .map_err(DbError::Query)?
            .ok_or_else(|| BudgetLedgerError::NotFound(reservation_id.to_owned()))?;
        if row.state != ReservationState::Reserved.as_str() {
            return Err(BudgetLedgerError::AlreadyFinalized(
                reservation_id.to_owned(),
            ));
        }

        let ts = millis(now);
        let settled_i64 = to_i64_saturating(actual_cents);
        let cas = execution_budget_reservation::Entity::update_many()
            .col_expr(
                execution_budget_reservation::Column::State,
                Expr::value(ReservationState::Settled.as_str()),
            )
            .col_expr(
                execution_budget_reservation::Column::SettledCents,
                Expr::value(settled_i64),
            )
            .col_expr(
                execution_budget_reservation::Column::UpdatedAt,
                Expr::value(ts),
            )
            .filter(execution_budget_reservation::Column::Id.eq(reservation_id))
            .filter(
                execution_budget_reservation::Column::State.eq(ReservationState::Reserved.as_str()),
            )
            .exec(&txn)
            .await
            .map_err(DbError::Query)?;
        if cas.rows_affected != 1 {
            return Err(BudgetLedgerError::AlreadyFinalized(
                reservation_id.to_owned(),
            ));
        }

        let reserved_cents = u64::try_from(row.reserved_cents).unwrap_or(0);
        let breakdown = settle_hold(reserved_cents, actual_cents);
        let agent_id = AgentId::parse(&row.agent_id).map_err(|_| DbError::CorruptValue {
            column: "execution_budget_reservations.agent_id",
            value: row.agent_id.clone(),
        })?;

        // Leaf-only Agent spend increment (never touch reports_to ancestors).
        configured_agent::Entity::update_many()
            .col_expr(
                configured_agent::Column::BudgetSpentCents,
                Expr::col(configured_agent::Column::BudgetSpentCents).add(settled_i64),
            )
            .col_expr(configured_agent::Column::UpdatedAt, Expr::value(ts))
            .filter(configured_agent::Column::Id.eq(agent_id.as_str()))
            .exec(&txn)
            .await
            .map_err(DbError::Query)?;

        let agent = configured_agent::Entity::find_by_id(agent_id.as_str())
            .one(&txn)
            .await
            .map_err(DbError::Query)?;
        let agent_spent_cents = agent.as_ref().map_or(actual_cents, |a| {
            u64::try_from(a.budget_spent_cents).unwrap_or(0)
        });
        let agent_limit_cents = agent
            .as_ref()
            .and_then(|a| a.budget_limit_cents)
            .and_then(|v| u64::try_from(v).ok());

        // Roll room_threads.budget_spent_cents up rooms.parent (cycle-guarded, max 8 hops).
        let mut rolled_up_threads = Vec::new();
        let mut thread_spent_cents = None;
        let mut thread_allocated_cents = None;
        let thread_id = row.thread_id.map(RoomId::new);
        if let Some(start) = thread_id {
            let mut visited = BTreeSet::new();
            let mut cursor = Some(start.get());
            for hop in 0..8 {
                let Some(rid) = cursor else {
                    break;
                };
                if !visited.insert(rid) {
                    break;
                }
                let Some(rt) = room_thread::Entity::find_by_id(rid)
                    .one(&txn)
                    .await
                    .map_err(DbError::Query)?
                else {
                    break;
                };
                let next_parent = room::Entity::find_by_id(rid)
                    .select_only()
                    .column(room::Column::Parent)
                    .into_tuple::<Option<i64>>()
                    .one(&txn)
                    .await
                    .map_err(DbError::Query)?
                    .flatten();
                let updated_spent = rt.budget_spent_cents.saturating_add(settled_i64);
                let mut active: room_thread::ActiveModel = rt.clone().into();
                active.budget_spent_cents = Set(updated_spent);
                active.updated_at = Set(ts);
                active.update(&txn).await.map_err(DbError::Query)?;
                rolled_up_threads.push(RoomId::new(rid));
                if hop == 0 {
                    thread_spent_cents = Some(u64::try_from(updated_spent).unwrap_or(0));
                    thread_allocated_cents = rt
                        .budget_allocated_cents
                        .and_then(|v| u64::try_from(v).ok());
                }
                cursor = next_parent;
            }
        }

        txn.commit().await.map_err(DbError::Query)?;
        Ok(SettledBudgetReservation {
            id: row.id,
            agent_id,
            thread_id,
            reserved_cents: breakdown.reserved_cents,
            settled_cents: breakdown.settled_cents,
            refunded_cents: breakdown.refunded_cents,
            overage_cents: breakdown.overage_cents,
            agent_spent_cents,
            agent_limit_cents,
            thread_spent_cents,
            thread_allocated_cents,
            rolled_up_threads,
        })
    }

    /// Releases an active reservation with zero spend, refunding its reserved cents in full.
    ///
    /// # Errors
    ///
    /// [`BudgetLedgerError`] if the reservation does not exist, is already finalized, or SQLite
    /// fails.
    pub async fn release_reservation(
        &self,
        reservation_id: &str,
        now: Timestamp,
    ) -> Result<ReleasedBudgetReservation, BudgetLedgerError> {
        let txn = begin_write(&self.conn).await?;
        let row = execution_budget_reservation::Entity::find_by_id(reservation_id)
            .one(&txn)
            .await
            .map_err(DbError::Query)?
            .ok_or_else(|| BudgetLedgerError::NotFound(reservation_id.to_owned()))?;
        if row.state != ReservationState::Reserved.as_str() {
            return Err(BudgetLedgerError::AlreadyFinalized(
                reservation_id.to_owned(),
            ));
        }
        let cas = execution_budget_reservation::Entity::update_many()
            .col_expr(
                execution_budget_reservation::Column::State,
                Expr::value(ReservationState::Released.as_str()),
            )
            .col_expr(
                execution_budget_reservation::Column::SettledCents,
                Expr::value(0_i64),
            )
            .col_expr(
                execution_budget_reservation::Column::UpdatedAt,
                Expr::value(millis(now)),
            )
            .filter(execution_budget_reservation::Column::Id.eq(reservation_id))
            .filter(
                execution_budget_reservation::Column::State.eq(ReservationState::Reserved.as_str()),
            )
            .exec(&txn)
            .await
            .map_err(DbError::Query)?;
        if cas.rows_affected != 1 {
            return Err(BudgetLedgerError::AlreadyFinalized(
                reservation_id.to_owned(),
            ));
        }
        let reserved = u64::try_from(row.reserved_cents).unwrap_or(0);
        let refunded = refund_hold(reserved).refunded_cents;
        let agent_id = AgentId::parse(&row.agent_id).map_err(|_| DbError::CorruptValue {
            column: "execution_budget_reservations.agent_id",
            value: row.agent_id.clone(),
        })?;
        txn.commit().await.map_err(DbError::Query)?;
        Ok(ReleasedBudgetReservation {
            id: row.id,
            agent_id,
            thread_id: row.thread_id.map(RoomId::new),
            refunded_cents: refunded,
        })
    }

    /// Reads the current USD budget snapshot for `agent_id` and optional `thread_id`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when querying fails.
    pub async fn snapshot(
        &self,
        agent_id: &AgentId,
        thread_id: Option<RoomId>,
        now: Timestamp,
    ) -> Result<StoredBudgetSnapshot, DbError> {
        let month = period_month(now);
        let agent = configured_agent::Entity::find_by_id(agent_id.as_str())
            .one(&self.conn)
            .await?;
        let agent_limit_cents = agent
            .as_ref()
            .and_then(|a| a.budget_limit_cents)
            .and_then(|v| u64::try_from(v).ok());
        let agent_spent_cents = agent
            .as_ref()
            .map_or(0, |a| u64::try_from(a.budget_spent_cents).unwrap_or(0));
        let agent_active_reserved_cents =
            sum_active_agent_turn_holds(&self.conn, agent_id.as_str(), &month).await?;

        let (
            thread_allocated_cents,
            thread_spent_cents,
            thread_active_turn_reserved_cents,
            thread_child_delegation_holds_cents,
        ) = if let Some(tid) = thread_id {
            let rt = room_thread::Entity::find_by_id(tid.get())
                .one(&self.conn)
                .await?;
            let alloc = rt
                .as_ref()
                .and_then(|t| t.budget_allocated_cents)
                .and_then(|v| u64::try_from(v).ok());
            let spent = rt
                .as_ref()
                .map_or(0, |t| u64::try_from(t.budget_spent_cents).unwrap_or(0));
            let turns = sum_active_thread_turn_holds(&self.conn, tid).await?;
            let child_holds = sum_active_child_delegation_holds(&self.conn, tid).await?;
            (alloc, spent, turns, child_holds)
        } else {
            (None, 0, 0, 0)
        };

        Ok(StoredBudgetSnapshot {
            period_month: month,
            agent_limit_cents,
            agent_spent_cents,
            agent_active_reserved_cents,
            thread_allocated_cents,
            thread_spent_cents,
            thread_active_turn_reserved_cents,
            thread_child_delegation_holds_cents,
        })
    }

    /// Lists all reservations recorded for `thread_id`, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn list_for_thread(
        &self,
        thread_id: RoomId,
    ) -> Result<Vec<StoredBudgetReservation>, DbError> {
        execution_budget_reservation::Entity::find()
            .filter(execution_budget_reservation::Column::ThreadId.eq(thread_id.get()))
            .order_by_asc(execution_budget_reservation::Column::CreatedAt)
            .order_by_asc(execution_budget_reservation::Column::Id)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }
}

/// Releases all `state = 'reserved'` holds bound to any Thread in `thread_ids` within `txn`.
///
/// Returns the total USD cents refunded.
pub(crate) async fn release_for_threads_in_txn(
    txn: &DatabaseTransaction,
    thread_ids: &[RoomId],
    now: Timestamp,
) -> Result<u64, DbError> {
    if thread_ids.is_empty() {
        return Ok(0);
    }
    let ids: Vec<i64> = thread_ids.iter().map(|r| r.get()).collect();
    let active_rows = execution_budget_reservation::Entity::find()
        .filter(execution_budget_reservation::Column::ThreadId.is_in(ids.clone()))
        .filter(execution_budget_reservation::Column::State.eq(ReservationState::Reserved.as_str()))
        .all(txn)
        .await?;
    if active_rows.is_empty() {
        return Ok(0);
    }
    let total_refunded: u64 = active_rows
        .iter()
        .map(|r| refund_hold(u64::try_from(r.reserved_cents).unwrap_or(0)).refunded_cents)
        .fold(0u64, u64::saturating_add);
    execution_budget_reservation::Entity::update_many()
        .col_expr(
            execution_budget_reservation::Column::State,
            Expr::value(ReservationState::Released.as_str()),
        )
        .col_expr(
            execution_budget_reservation::Column::SettledCents,
            Expr::value(0_i64),
        )
        .col_expr(
            execution_budget_reservation::Column::UpdatedAt,
            Expr::value(millis(now)),
        )
        .filter(execution_budget_reservation::Column::ThreadId.is_in(ids))
        .filter(execution_budget_reservation::Column::State.eq(ReservationState::Reserved.as_str()))
        .exec(txn)
        .await?;
    Ok(total_refunded)
}

/// Sums active `execution_turn` holds for `agent_id` in `month`.
async fn sum_active_agent_turn_holds(
    conn: &impl ConnectionTrait,
    agent_id: &str,
    month: &str,
) -> Result<u64, DbError> {
    let rows: Vec<i64> = execution_budget_reservation::Entity::find()
        .select_only()
        .column(execution_budget_reservation::Column::ReservedCents)
        .filter(execution_budget_reservation::Column::AgentId.eq(agent_id))
        .filter(execution_budget_reservation::Column::PeriodMonth.eq(month))
        .filter(
            execution_budget_reservation::Column::Kind.eq(ReservationKind::ExecutionTurn.as_str()),
        )
        .filter(execution_budget_reservation::Column::State.eq(ReservationState::Reserved.as_str()))
        .into_tuple()
        .all(conn)
        .await?;
    Ok(rows
        .into_iter()
        .map(|v| u64::try_from(v).unwrap_or(0))
        .fold(0u64, u64::saturating_add))
}

/// Sums active `execution_turn` holds on `thread_id`.
async fn sum_active_thread_turn_holds(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
) -> Result<u64, DbError> {
    let rows: Vec<i64> = execution_budget_reservation::Entity::find()
        .select_only()
        .column(execution_budget_reservation::Column::ReservedCents)
        .filter(execution_budget_reservation::Column::ThreadId.eq(thread_id.get()))
        .filter(
            execution_budget_reservation::Column::Kind.eq(ReservationKind::ExecutionTurn.as_str()),
        )
        .filter(execution_budget_reservation::Column::State.eq(ReservationState::Reserved.as_str()))
        .into_tuple()
        .all(conn)
        .await?;
    Ok(rows
        .into_iter()
        .map(|v| u64::try_from(v).unwrap_or(0))
        .fold(0u64, u64::saturating_add))
}

/// Sums active `delegation_hold` rows currently reserved on direct children of `parent_thread_id`.
pub(crate) async fn sum_active_child_delegation_holds(
    conn: &impl ConnectionTrait,
    parent_thread_id: RoomId,
) -> Result<u64, DbError> {
    let child_ids: Vec<i64> = room::Entity::find()
        .select_only()
        .column(room::Column::Id)
        .filter(room::Column::Parent.eq(parent_thread_id.get()))
        .into_tuple()
        .all(conn)
        .await?;
    if child_ids.is_empty() {
        return Ok(0);
    }
    let rows: Vec<i64> = execution_budget_reservation::Entity::find()
        .select_only()
        .column(execution_budget_reservation::Column::ReservedCents)
        .filter(execution_budget_reservation::Column::ThreadId.is_in(child_ids))
        .filter(
            execution_budget_reservation::Column::Kind.eq(ReservationKind::DelegationHold.as_str()),
        )
        .filter(execution_budget_reservation::Column::State.eq(ReservationState::Reserved.as_str()))
        .into_tuple()
        .all(conn)
        .await?;
    Ok(rows
        .into_iter()
        .map(|v| u64::try_from(v).unwrap_or(0))
        .fold(0u64, u64::saturating_add))
}

fn to_i64_saturating(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn from_row(row: execution_budget_reservation::Model) -> Result<StoredBudgetReservation, DbError> {
    let agent_id = AgentId::parse(&row.agent_id).map_err(|_| DbError::CorruptValue {
        column: "execution_budget_reservations.agent_id",
        value: row.agent_id.clone(),
    })?;
    let kind = ReservationKind::parse(&row.kind).ok_or_else(|| DbError::CorruptValue {
        column: "execution_budget_reservations.kind",
        value: row.kind.clone(),
    })?;
    let state = ReservationState::parse(&row.state).ok_or_else(|| DbError::CorruptValue {
        column: "execution_budget_reservations.state",
        value: row.state.clone(),
    })?;
    Ok(StoredBudgetReservation {
        id: row.id,
        agent_id,
        thread_id: row.thread_id.map(RoomId::new),
        run_id: row.run_id,
        kind,
        period_month: row.period_month,
        reserved_cents: u64::try_from(row.reserved_cents).unwrap_or(0),
        settled_cents: u64::try_from(row.settled_cents).unwrap_or(0),
        state,
        fence_token: u64::try_from(row.fence_token).unwrap_or(1),
        created_at: instant(row.created_at)?,
        updated_at: instant(row.updated_at)?,
    })
}
