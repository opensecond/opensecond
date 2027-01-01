//! Server adapter for USD LLM execution and delegation budget reservations (`BudgetLedgerStore`).
//!
//! Coordinates pre-turn USD holds, post-turn exact settlement, full refund on failure/cancel,
//! and emits `kernel.budget.brake` [`opensecond_plugin_sdk::PluginEvent`]s via [`KernelEventPublisher`] whenever soft
//! warning, hard brake, or ceiling refusal thresholds fire.

use std::sync::Arc;

use opensecond_core::agents::AgentId;
use opensecond_core::supervise::{BrakeDecision, BrakeThresholds, BudgetLimits, WorkBudget};
use opensecond_core::{Clock, RandomSource, RoomId};
use opensecond_db::{
    BudgetLedgerError, BudgetLedgerStore, DbError, ReleasedBudgetReservation, ReserveTurnRequest,
    SettledBudgetReservation, StoredBudgetReservation, StoredBudgetSnapshot,
};
use opensecond_plugin_sdk::{BudgetBrakeEvent, KernelEventPublisher, TOPIC_BUDGET_BRAKE};

/// Service wrapping [`BudgetLedgerStore`] with unique id generation and `kernel.budget.brake` events.
#[derive(Clone, Debug)]
pub struct BudgetLedgerService {
    store: BudgetLedgerStore,
    events: KernelEventPublisher,
    clock: Arc<dyn Clock>,
    random: Arc<dyn RandomSource>,
}

impl BudgetLedgerService {
    /// Constructs a new USD budget ledger service.
    #[must_use]
    pub fn new(
        store: BudgetLedgerStore,
        events: KernelEventPublisher,
        clock: Arc<dyn Clock>,
        random: Arc<dyn RandomSource>,
    ) -> Self {
        Self {
            store,
            events,
            clock,
            random,
        }
    }

    /// Underlying database store.
    #[must_use]
    pub const fn store(&self) -> &BudgetLedgerStore {
        &self.store
    }

    /// Generates a unique reservation id using the injected [`RandomSource`].
    pub(crate) fn next_id(&self, prefix: &str) -> String {
        let mut bytes = [0u8; 8];
        if self.random.fill(&mut bytes).is_err() {
            let nanos = self.clock.now().as_nanosecond().to_le_bytes();
            bytes.copy_from_slice(&nanos[..8]);
        }
        let val = u64::from_le_bytes(bytes);
        format!("{prefix}-{val:016x}")
    }

    /// Reserves `estimated_cents` before starting an LLM/worker/runner turn.
    ///
    /// Emits `kernel.budget.brake` when the reservation is refused due to budget exhaustion.
    ///
    /// # Errors
    ///
    /// [`BudgetLedgerError`].
    pub async fn reserve_turn(
        &self,
        agent_id: AgentId,
        thread_id: Option<RoomId>,
        run_id: Option<i64>,
        estimated_cents: u64,
        fence_token: u64,
    ) -> Result<StoredBudgetReservation, BudgetLedgerError> {
        let now = self.clock.now();
        let req = ReserveTurnRequest {
            id: self.next_id("res"),
            agent_id: agent_id.clone(),
            thread_id,
            run_id,
            estimated_cents,
            fence_token,
        };
        match self.store.reserve_turn(req, now).await {
            Ok(res) => Ok(res),
            Err(BudgetLedgerError::Exceeded(refusal)) => {
                if let Ok(snap) = self.store.snapshot(&agent_id, thread_id, now).await {
                    let (spent, limit) = if refusal.to_string().starts_with("thread") {
                        (
                            snap.thread_spent_cents,
                            snap.thread_allocated_cents.unwrap_or(0),
                        )
                    } else {
                        (snap.agent_spent_cents, snap.agent_limit_cents.unwrap_or(0))
                    };
                    self.emit_brake(&agent_id, thread_id, "exceeded", spent, limit);
                }
                Err(BudgetLedgerError::Exceeded(refusal))
            }
            Err(err) => Err(err),
        }
    }

    /// Settles an active reservation against `actual_cents`, crediting **only** the executing leaf
    /// Agent and rolling `room_threads.budget_spent_cents` up `parent_thread_id`.
    ///
    /// Emits `kernel.budget.brake` if soft warning or hard brake thresholds are reached.
    ///
    /// # Errors
    ///
    /// [`BudgetLedgerError`].
    pub async fn settle_turn(
        &self,
        reservation_id: &str,
        actual_cents: u64,
    ) -> Result<SettledBudgetReservation, BudgetLedgerError> {
        let settled = self
            .store
            .settle_reservation(reservation_id, actual_cents, self.clock.now())
            .await?;
        self.check_and_emit_brake(
            &settled.agent_id,
            settled.thread_id,
            settled.agent_spent_cents,
            settled.agent_limit_cents,
        );
        self.check_and_emit_brake(
            &settled.agent_id,
            settled.thread_id,
            settled.thread_spent_cents.unwrap_or(0),
            settled.thread_allocated_cents,
        );
        Ok(settled)
    }

    /// Releases an active reservation in full (e.g., on failure or cancellation).
    ///
    /// # Errors
    ///
    /// [`BudgetLedgerError`].
    pub async fn release(
        &self,
        reservation_id: &str,
    ) -> Result<ReleasedBudgetReservation, BudgetLedgerError> {
        self.store
            .release_reservation(reservation_id, self.clock.now())
            .await
    }

    /// Reads the current USD budget snapshot for `agent_id` and optional `thread_id`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn snapshot(
        &self,
        agent_id: &AgentId,
        thread_id: Option<RoomId>,
    ) -> Result<StoredBudgetSnapshot, DbError> {
        self.store
            .snapshot(agent_id, thread_id, self.clock.now())
            .await
    }

    fn check_and_emit_brake(
        &self,
        agent_id: &AgentId,
        thread_id: Option<RoomId>,
        spent_cents: u64,
        limit_cents: Option<u64>,
    ) {
        let Some(limit) = limit_cents.filter(|&l| l > 0) else {
            return;
        };
        let mut budget = WorkBudget::new(BudgetLimits {
            max_tokens: u64::MAX,
            max_cost_cents: limit,
            max_turns: u64::MAX,
            max_duration_secs: u64::MAX,
        });
        budget.own_spent.cost_cents = spent_cents;
        match budget.evaluate(&BrakeThresholds::default()) {
            Ok(BrakeDecision::SoftWarn { .. }) => {
                self.emit_brake(agent_id, thread_id, "soft_warn", spent_cents, limit);
            }
            Ok(BrakeDecision::HardBrake { .. }) => {
                self.emit_brake(agent_id, thread_id, "hard_brake", spent_cents, limit);
            }
            Ok(BrakeDecision::Ok) | Err(_) => {}
        }
    }

    fn emit_brake(
        &self,
        agent_id: &AgentId,
        thread_id: Option<RoomId>,
        brake_status: &str,
        spent_cents: u64,
        limit_cents: u64,
    ) {
        let event = BudgetBrakeEvent {
            agent_id: agent_id.as_str().to_owned(),
            thread_id: thread_id.map(RoomId::get),
            brake_status: brake_status.to_owned(),
            spent_cents,
            limit_cents,
        };
        if let Err(err) = self.events.publish_typed(TOPIC_BUDGET_BRAKE, &event) {
            tracing::warn!(%err, agent = %agent_id, "failed to publish kernel.budget.brake");
        }
    }
}
