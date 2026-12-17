//! The Wake plugin's state: the gate, the clock and the one writer that keeps receipts,
//! outcomes and calibration in order.
//!
//! The gate answers inside the kernel's `wake_gate` budget, so nothing it decides waits on the
//! database: every write goes, in order, through one queue to one task. A batch decided again
//! with the same verdict (a deferred batch, looked at each tick) is not written again.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use opensecond_core::Clock;
use opensecond_plugin_sdk::{
    PluginContext, PluginError, PluginHealth, TurnCompletedEvent, TurnOutcome, WakeGateAction,
    WakeGateInput, WakePostedEvent,
};
use opensecond_wake::WakeStoreSnapshot;
use tokio::sync::{mpsc, oneshot};

use crate::gate::{
    Applied, Gate, GateConfig, GateEvent, GateInput, GateReceipt, Outcome, Verdict, WakeMode,
};
use crate::store::{ReceiptRow, WakePersistence};

/// How often the gate forgets what is older than three days (seconds).
const PRUNE_EVERY_SECS: i64 = 3_600;

enum Write {
    Receipt(Box<GateReceipt>),
    Posted {
        receipt_id: String,
        message_id: i64,
    },
    Outcome {
        receipt_id: String,
        outcome: Outcome,
        tool_count: u32,
        at_secs: i64,
    },
    Engine(Box<WakeStoreSnapshot>),
    Flush(oneshot::Sender<()>),
}

#[derive(Debug, Default)]
struct Marks {
    /// Per room: the last receipt written (id, verdict, what was applied).
    written: HashMap<i64, (String, Verdict, &'static str)>,
    pruned_at: i64,
    last_error: Option<String>,
}

#[derive(Debug)]
struct Inner {
    gate: Mutex<Gate>,
    marks: Mutex<Marks>,
    store: OnceLock<WakePersistence>,
    writes: OnceLock<mpsc::UnboundedSender<Write>>,
    clock: OnceLock<Arc<dyn Clock>>,
}

/// The gate and what it keeps, shared by the hooks and the routes.
#[derive(Clone, Debug)]
pub(crate) struct WakeGateService {
    inner: Arc<Inner>,
}

impl WakeGateService {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                gate: Mutex::new(Gate::new(GateConfig::default(), None)),
                marks: Mutex::default(),
                store: OnceLock::new(),
                writes: OnceLock::new(),
                clock: OnceLock::new(),
            }),
        }
    }

    fn gate(&self) -> std::sync::MutexGuard<'_, Gate> {
        self.inner
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn marks(&self) -> std::sync::MutexGuard<'_, Marks> {
        self.inner
            .marks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> jiff::Timestamp {
        self.inner
            .clock
            .get()
            .map_or_else(jiff::Timestamp::now, |clock| clock.now())
    }

    fn send(&self, write: Write) {
        if let Some(writes) = self.inner.writes.get()
            && writes.send(write).is_err()
        {
            tracing::warn!("wake: the writer has stopped; a write was lost");
        }
    }

    pub(crate) fn store(&self) -> Result<&WakePersistence, PluginError> {
        self.inner
            .store
            .get()
            .ok_or_else(|| PluginError::Storage("the wake plugin is not initialized".to_owned()))
    }

    /// Loads the saved configuration and calibration and starts the writer.
    pub(crate) async fn init(&self, ctx: &PluginContext) -> Result<(), PluginError> {
        let store = WakePersistence::new(ctx.plugin_store()?.clone());
        let config = store.load_config().await?.unwrap_or_default();
        let snapshot = match store.load_engine().await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                tracing::warn!(%error, "wake: the saved calibration could not be read; starting fresh");
                None
            }
        };
        *self.gate() = Gate::new(config, snapshot);
        drop(self.inner.clock.set(ctx.clock_arc()));
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(writer(store.clone(), rx, Arc::clone(&self.inner)));
        drop(self.inner.writes.set(tx));
        drop(self.inner.store.set(store));
        let now = self.now().as_second();
        let mut marks = self.marks();
        marks.pruned_at = now;
        Ok(())
    }

    pub(crate) fn health(&self) -> PluginHealth {
        if self.inner.store.get().is_none() {
            return PluginHealth::degraded("the wake gate is awaiting kernel initialization");
        }
        match &self.marks().last_error {
            Some(error) => PluginHealth::degraded(format!("a write failed: {error}")),
            None => PluginHealth::healthy(),
        }
    }

    pub(crate) fn config(&self) -> GateConfig {
        self.gate().config().clone()
    }

    /// Replaces the configuration (calibration kept) and saves it.
    pub(crate) async fn set_config(&self, config: GateConfig) -> Result<(), PluginError> {
        self.store()?.save_config(&config).await?;
        self.gate().reconfigure(config);
        Ok(())
    }

    pub(crate) fn source_views(&self, limit: usize) -> Vec<crate::dto::WakeSourceView> {
        let now = self.now();
        let gate = self.gate();
        let mut sources = gate.sources();
        sources.sort_by(|a, b| {
            (b.acted + b.no_reply)
                .cmp(&(a.acted + a.no_reply))
                .then_with(|| a.source.as_str().cmp(b.source.as_str()))
        });
        sources
            .into_iter()
            .take(limit)
            .map(|stats| {
                let eff = gate.effective_source(&stats, now);
                crate::dto::WakeSourceView {
                    posterior: stats.posterior_p(),
                    effective_posterior: eff.posterior_p,
                    source: stats.source.as_str().to_owned(),
                    acted: stats.acted,
                    no_reply: stats.no_reply,
                    threshold_offset: stats.threshold_offset,
                    effective_threshold_offset: eff.effective_threshold_offset,
                    weighted_acted: stats.drift.weighted_acted,
                    weighted_no_reply: stats.drift.weighted_no_reply,
                    cusum_up: stats.drift.cusum_up,
                    cusum_down: stats.drift.cusum_down,
                    change_points: stats.drift.change_points,
                    last_updated_at: stats
                        .last_updated_at
                        .map(opensecond_wake::Timestamp::unix_secs),
                }
            })
            .collect()
    }

    pub(crate) async fn receipts(
        &self,
        since_secs: i64,
        limit: u32,
    ) -> Result<Vec<ReceiptRow>, PluginError> {
        self.store()?.since(since_secs, limit).await
    }

    pub(crate) fn now_secs(&self) -> i64 {
        self.now().as_second()
    }

    /// The gate's answer on a due batch (off: wake, nothing kept).
    pub(crate) fn wake_gate(&self, input: &WakeGateInput) -> WakeGateAction {
        let gate_input = GateInput {
            room: input.room,
            events: input
                .events
                .iter()
                .map(|event| GateEvent {
                    id: event.id,
                    kind: event.kind.clone(),
                    text: event.text.clone(),
                    at: event.at,
                })
                .collect(),
            now: input.now,
            wakes_last_hour: input.wakes_last_hour,
            quiet: input.quiet,
        };
        let receipt = {
            let mut gate = self.gate();
            if gate.config().mode == WakeMode::Off {
                return WakeGateAction::Wake;
            }
            let prune = {
                let mut marks = self.marks();
                let due = input.now.as_second() - marks.pruned_at >= PRUNE_EVERY_SECS;
                if due {
                    marks.pruned_at = input.now.as_second();
                }
                due
            };
            if prune {
                gate.prune(input.now);
            }
            gate.decide(&gate_input)
        };
        let action = match receipt.applied {
            Applied::Wake => WakeGateAction::Wake,
            Applied::Ask => WakeGateAction::Ask,
            Applied::Hold { until } => jiff::Timestamp::from_second(until)
                .map_or(WakeGateAction::Wake, |until| WakeGateAction::Hold { until }),
        };
        let fresh = {
            let mut marks = self.marks();
            let mark = (
                receipt.receipt_id.clone(),
                receipt.verdict,
                receipt.applied.as_str(),
            );
            let fresh = marks.written.get(&receipt.room_id) != Some(&mark);
            if fresh {
                marks.written.insert(receipt.room_id, mark);
            }
            fresh
        };
        if fresh {
            self.send(Write::Receipt(Box::new(receipt)));
        }
        action
    }

    /// The room woke: the receipt waiting for it learns its message and whether it went out
    /// with Ask framing.
    pub(crate) fn wake_posted(&self, event: &WakePostedEvent) {
        let receipt_id = self
            .gate()
            .posted_with_ask(event.room, event.message_id, event.asked);
        if let Some(receipt_id) = receipt_id {
            self.marks().written.remove(&event.room.get());
            self.send(Write::Posted {
                receipt_id,
                message_id: event.message_id.get(),
            });
        }
    }

    /// A turn ended: if a gated wake started it, its outcome joins the receipt, calibrates
    /// the batch's sources (including Ask answers), and persists the updated calibration state.
    pub(crate) fn after_turn(&self, event: &TurnCompletedEvent) {
        let outcome = outcome_of(event.outcome, event.tool_count);
        let (joined, snapshot) = {
            let mut gate = self.gate();
            let joined = gate.outcome(event.prompt_message_id, outcome, event.completed_at);
            let snapshot = (joined.is_some() && outcome != Outcome::Cut).then(|| gate.snapshot());
            (joined, snapshot)
        };
        let Some(receipt_id) = joined else {
            return;
        };
        self.send(Write::Outcome {
            receipt_id,
            outcome,
            tool_count: event.tool_count,
            at_secs: event.completed_at.as_second(),
        });
        if let Some(snapshot) = snapshot {
            self.send(Write::Engine(Box::new(snapshot)));
        }
    }

    /// Saves the calibration and waits for every write before it.
    pub(crate) async fn flush(&self) {
        if self.inner.writes.get().is_none() {
            return;
        }
        let snapshot = self.gate().snapshot();
        self.send(Write::Engine(Box::new(snapshot)));
        let (tx, rx) = oneshot::channel();
        self.send(Write::Flush(tx));
        drop(rx.await);
    }
}

/// How a turn ended, as the gate learns from it: a quiet turn that used tools worked.
#[must_use]
pub(crate) const fn outcome_of(outcome: TurnOutcome, tool_count: u32) -> Outcome {
    match outcome {
        TurnOutcome::Replied => Outcome::Replied,
        TurnOutcome::NoReply if tool_count > 0 => Outcome::Worked,
        TurnOutcome::NoReply => Outcome::NoReply,
        TurnOutcome::Stopped | TurnOutcome::Failed => Outcome::Cut,
    }
}

async fn writer(store: WakePersistence, mut rx: mpsc::UnboundedReceiver<Write>, inner: Arc<Inner>) {
    while let Some(write) = rx.recv().await {
        let result = match write {
            Write::Receipt(receipt) => store.record(&receipt).await,
            Write::Posted {
                receipt_id,
                message_id,
            } => store.posted(&receipt_id, message_id).await,
            Write::Outcome {
                receipt_id,
                outcome,
                tool_count,
                at_secs,
            } => {
                store
                    .outcome(&receipt_id, outcome, tool_count, at_secs)
                    .await
            }
            Write::Engine(snapshot) => store.save_engine(&snapshot).await,
            Write::Flush(done) => {
                done.send(()).ok();
                Ok(())
            }
        };
        let mut marks = inner.marks.lock().unwrap_or_else(PoisonError::into_inner);
        match result {
            Ok(()) => marks.last_error = None,
            Err(error) => {
                tracing::warn!(%error, "wake: a write failed");
                marks.last_error = Some(error.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_turn_that_used_tools_worked() {
        assert_eq!(outcome_of(TurnOutcome::NoReply, 0), Outcome::NoReply);
        assert_eq!(outcome_of(TurnOutcome::NoReply, 2), Outcome::Worked);
        assert_eq!(outcome_of(TurnOutcome::Replied, 0), Outcome::Replied);
        assert_eq!(outcome_of(TurnOutcome::Failed, 3), Outcome::Cut);
    }
}
