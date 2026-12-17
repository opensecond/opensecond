//! The gate itself, synchronous and zero-I/O: a room's waiting events in, a verdict and a
//! receipt out; the real turn's outcome back in, calibration updated.
//!
//! The server's wake rule ([`opensecond_core::wake`]) decides *when* a room's batch of events
//! is due (urgent kinds at once, others after 90 s or 10 events) and keeps the hourly
//! ceilings. The gate answers the next question: is this batch worth a model turn at all?
//! Each event not seen before is ingested once into a [`opensecond_wake::WakeEngine`]; the batch
//! verdict is then:
//!
//! - **wake** when any event crossed the Value of Computation threshold, or a coalescing
//!   bucket of the room's came due;
//! - **ask** when none did but one looks addressed while the assistant's record on its source
//!   is poor (Latif et al. 2026's closed form, [`opensecond_wake::ask`]): the turn is framed to
//!   ask the owner one question instead of acting;
//! - **defer** when the events are coalescing (at most the bucket's 15 minutes) or deferred
//!   to the end of quiet hours;
//! - **drop** when every event fell below the floor: in Active mode they wait for the room's
//!   next wake, or [`GateConfig::digest_after_secs`] at most, and are never discarded.
//!
//! In [`WakeMode::Shadow`] the verdict is only recorded and the room wakes as before, so every
//! receipt meets the real outcome (`NO_REPLY` or a reply) and the calibration learns from all
//! of them. In [`WakeMode::Active`] the verdict is applied, except for the kinds the assistant
//! scheduled itself or that someone waits on ([`GateConfig::always_wake_kinds`]).

use std::collections::{BTreeSet, HashMap};

use opensecond_core::{MessageId, RoomId};
use opensecond_wake::{
    AskConfig, CalibratedParams, CalibrationConfig, InMemoryWakeStore, IngestReceipt, LeaseId,
    RuntimeState, ScopeId, SourceKey, SourceStats, StoreError, TargetId, Timestamp, VocConfig,
    WakeConfig, WakeDecision, WakeEngine, WakeError, WakeOutcome, WakeStoreSnapshot, delay_loss,
    effective_parameters_at, wake_cost,
};
use serde::{Deserialize, Serialize};

use crate::classify::{KindClassifier, SCOPE, signal_of, target_key};

/// How the gate takes part in waking.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum WakeMode {
    /// Not at all.
    Off,
    /// It decides and keeps receipts; every room wakes as before.
    Shadow,
    /// Its verdicts are applied (the default).
    #[default]
    Active,
}

impl WakeMode {
    /// The wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Shadow => "shadow",
            Self::Active => "active",
        }
    }
}

/// The gate's tunables (the parts of [`WakeConfig`] it changes, and its own).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateConfig {
    /// Off, shadow or active.
    pub mode: WakeMode,
    /// `VoC` cost weights; `base_cost` and `quiet_hours_penalty` are the ones fitted.
    pub voc: VocConfig,
    /// The act / ask / silent rule.
    pub ask: AskConfig,
    /// Whether per-source calibration forgets (half-life 7 days) and watches for changes.
    pub forgetting: bool,
    /// Kinds that always wake in Active mode: the assistant's own appointments, and what
    /// someone waits on.
    pub always_wake_kinds: Vec<String>,
    /// The longest a dropped batch waits for the room's next wake, in seconds (6 hours).
    pub digest_after_secs: i64,
}

impl Default for GateConfig {
    /// Active mode, with forgetting (7-day half-life and CUSUM drift detection) enabled, Ask
    /// calibration enabled, the 6-hour hold cap (`digest_after_secs`), and the constants chosen
    /// from replaying real event wakes (light congestion weight under the hourly ceiling, a
    /// 6-hour evaluation delay, and an Ask outcome kept selective with `κ = 5`, stakes ≥ 2).
    fn default() -> Self {
        Self {
            mode: WakeMode::Active,
            voc: VocConfig {
                base_cost: 0.5,
                congestion_weight: 1.0,
                hourly_wake_cap: 20,
                eval_delay_secs: 21_600.0,
                ..VocConfig::default()
            },
            ask: AskConfig {
                ask_effort: 5.0,
                min_stakes: 2.0,
                ..AskConfig::enabled()
            },
            forgetting: true,
            always_wake_kinds: [
                "checkin", "routine", "ask", "urgent", "owner", "room", "link", "limits", "watch",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            digest_after_secs: 6 * 3_600,
        }
    }
}

impl GateConfig {
    /// The engine configuration it implies.
    #[must_use]
    pub fn wake_config(&self) -> WakeConfig {
        WakeConfig {
            voc: self.voc.clone(),
            ask: self.ask.clone(),
            calibration: if self.forgetting {
                CalibrationConfig::adaptive()
            } else {
                CalibrationConfig::default()
            },
            ..WakeConfig::default()
        }
    }
}

/// One waiting event, as the wake rule read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateEvent {
    /// Its id.
    pub id: i64,
    /// Its kind (`thread`, `recheck`, ...).
    pub kind: String,
    /// Its text.
    pub text: String,
    /// When it was told.
    pub at: jiff::Timestamp,
}

/// A room's batch, due by the wake rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateInput {
    /// The room.
    pub room: RoomId,
    /// Its waiting events, oldest first.
    pub events: Vec<GateEvent>,
    /// Now.
    pub now: jiff::Timestamp,
    /// The room's wakes in the last hour.
    pub wakes_last_hour: u32,
    /// Whether it is quiet hours.
    pub quiet: bool,
}

/// The gate's own verdict on a batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Worth a turn now.
    Wake,
    /// Worth one question.
    Ask,
    /// Coalescing, or deferred past quiet hours.
    Defer,
    /// Below the floor.
    Drop,
}

impl Verdict {
    /// The wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Wake => "wake",
            Self::Ask => "ask",
            Self::Defer => "defer",
            Self::Drop => "drop",
        }
    }

    /// Whether the verdict spends a model turn now.
    #[must_use]
    pub const fn wakes(self) -> bool {
        matches!(self, Self::Wake | Self::Ask)
    }
}

/// What the wake rule should do with the batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "applied")]
pub enum Applied {
    /// Wake the room as usual.
    Wake,
    /// Wake it with the ask framing.
    Ask,
    /// Leave the events waiting until `until` (epoch seconds) or the room's next wake.
    Hold {
        /// Epoch seconds.
        until: i64,
    },
}

impl Applied {
    /// The wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Wake => "wake",
            Self::Ask => "ask",
            Self::Hold { .. } => "hold",
        }
    }
}

/// The math behind one event's part of a verdict.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventMath {
    /// The event.
    pub event_id: i64,
    /// Its kind.
    pub kind: String,
    /// Its calibration source.
    pub source: String,
    /// `wake_now`, `ask`, `coalesce`, `defer_until` or `drop`.
    pub decision: String,
    /// Calibrated action rate `p`.
    pub p: f64,
    /// Addressed probability `α`.
    pub alpha: f64,
    /// Expected stakes `V`.
    pub stakes: f64,
    /// `p · DelayLoss(V, dt, τ)`.
    pub benefit: f64,
    /// Wake cost now.
    pub cost: f64,
    /// The source's calibrated threshold offset.
    pub offset: f64,
    /// Why.
    pub reason: String,
    /// When the gate first read it (epoch seconds).
    pub seen_at: i64,
    /// The lease minted for it, if one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<String>,
}

/// A receipt: the gate's verdict on one batch, with the numbers behind it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateReceipt {
    /// Stable for the same batch: `<room>-<first event>-<last event>-<count>`.
    pub receipt_id: String,
    /// The room.
    pub room_id: i64,
    /// When (epoch seconds).
    pub at: i64,
    /// The mode it was made in.
    pub mode: WakeMode,
    /// The gate's verdict.
    pub verdict: Verdict,
    /// What the wake rule was told to do.
    pub applied: Applied,
    /// Why Active woke despite the verdict, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_reason: Option<String>,
    /// The events, with their math.
    pub events: Vec<EventMath>,
    /// `Σ benefit` over the batch.
    pub benefit: f64,
    /// Wake cost without `base_cost` and the quiet-hours penalty, plus the lowest source offset.
    pub measured_cost: f64,
    /// `base_cost` in effect.
    pub base_cost: f64,
    /// Quiet hours.
    pub quiet: bool,
    /// A coalescing bucket of the room's came due.
    pub bucket_due: bool,
    /// Leases the verdict's wake will settle.
    #[serde(default)]
    pub leases: Vec<String>,
}

impl GateReceipt {
    /// The distinct event kinds, sorted.
    #[must_use]
    pub fn kinds(&self) -> Vec<String> {
        self.events
            .iter()
            .map(|e| e.kind.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

/// How a real turn ended, as the gate learns from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The assistant said something.
    Replied,
    /// `NO_REPLY`, after using tools: it did something quietly (a recheck closing a task).
    Worked,
    /// `NO_REPLY` with no tool used.
    NoReply,
    /// Stopped or failed: nothing learned.
    Cut,
}

impl Outcome {
    /// The wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Replied => "replied",
            Self::Worked => "worked",
            Self::NoReply => "no_reply",
            Self::Cut => "cut",
        }
    }

    /// Parses a wire name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "replied" => Some(Self::Replied),
            "worked" => Some(Self::Worked),
            "no_reply" => Some(Self::NoReply),
            "cut" => Some(Self::Cut),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
struct Posted {
    receipt_id: String,
    sources: Vec<String>,
    leases: Vec<String>,
    asked: bool,
    at: i64,
}

/// The gate: a `opensecond-wake` engine and what it remembers between ticks.
#[derive(Debug)]
pub struct Gate {
    config: GateConfig,
    engine: WakeEngine<InMemoryWakeStore, KindClassifier>,
    seen: HashMap<i64, EventMath>,
    due: HashMap<String, Vec<String>>,
    pending: HashMap<i64, GateReceipt>,
    posted: HashMap<i64, Posted>,
}

/// How long the gate remembers events, buckets' leases and unanswered wakes (3 days).
const REMEMBER_SECS: i64 = 3 * 86_400;

impl Gate {
    /// A gate with `config` over `snapshot` (calibration and open buckets), if any.
    #[must_use]
    pub fn new(config: GateConfig, snapshot: Option<WakeStoreSnapshot>) -> Self {
        let store = snapshot.map_or_else(InMemoryWakeStore::new, InMemoryWakeStore::restore);
        let engine = WakeEngine::with_config(store, KindClassifier, config.wake_config());
        Self {
            config,
            engine,
            seen: HashMap::new(),
            due: HashMap::new(),
            pending: HashMap::new(),
            posted: HashMap::new(),
        }
    }

    /// Its configuration.
    #[must_use]
    pub const fn config(&self) -> &GateConfig {
        &self.config
    }

    /// Replaces the configuration, keeping calibration and buckets.
    pub fn reconfigure(&mut self, config: GateConfig) {
        let store = InMemoryWakeStore::restore(self.engine.store().snapshot());
        self.engine = WakeEngine::with_config(store, KindClassifier, config.wake_config());
        self.config = config;
    }

    /// What is worth keeping across restarts.
    #[must_use]
    pub fn snapshot(&self) -> WakeStoreSnapshot {
        self.engine.store().snapshot()
    }

    /// Every calibrated source.
    #[must_use]
    pub fn sources(&self) -> Vec<SourceStats> {
        self.engine
            .list_source_stats(&ScopeId::new(SCOPE))
            .unwrap_or_default()
    }

    /// Effective forgetting/CUSUM parameters for `stats` at `now`.
    #[must_use]
    pub fn effective_source(&self, stats: &SourceStats, now: jiff::Timestamp) -> CalibratedParams {
        effective_parameters_at(
            stats,
            1.0,
            &self.config.wake_config().calibration,
            to_bunyan(now),
        )
    }

    /// The verdict on `input`'s batch. Never fails: an engine error wakes the room (fail
    /// open), noted in the receipt.
    #[expect(
        clippy::too_many_lines,
        reason = "one pass: read the events, poll buckets, verdict, apply, receipt"
    )]
    pub fn decide(&mut self, input: &GateInput) -> GateReceipt {
        let now = to_bunyan(input.now);
        let scope = ScopeId::new(SCOPE);
        let target = target_key(input.room);
        let runtime = RuntimeState::default()
            .with_wakes_this_hour(input.wakes_last_hour)
            .with_quiet_hours(input.quiet, None);
        let cost = wake_cost(&runtime, &self.config.voc);

        let mut events = Vec::with_capacity(input.events.len());
        for event in &input.events {
            if let Some(math) = self.seen.get(&event.id) {
                events.push(math.clone());
                continue;
            }
            let signal = signal_of(
                input.room,
                event.id,
                &event.kind,
                &event.text,
                to_bunyan(event.at),
            );
            let source = signal.source.as_str().to_owned();
            let math = match self.engine.ingest_signal(signal, &runtime) {
                Ok(receipt) => self.math_of(event, source, &receipt, cost, now),
                Err(WakeError::Store(StoreError::DuplicateSignal { .. })) => {
                    fail_open(event, source, cost, now, "read before")
                }
                Err(error) => fail_open(event, source, cost, now, &error.to_string()),
            };
            self.seen.insert(event.id, math.clone());
            events.push(math);
        }

        if let Ok(leases) = self.engine.poll_due(&scope, now) {
            for lease in leases {
                self.due
                    .entry(lease.target.as_str().to_owned())
                    .or_default()
                    .push(lease.lease_id.as_str().to_owned());
            }
        }
        let bucket_due = self.due.get(&target).is_some_and(|l| !l.is_empty());

        let any = |d: &str| events.iter().any(|e| e.decision == d);
        let verdict = if any("wake_now") || any("fail_open") || bucket_due {
            Verdict::Wake
        } else if any("ask") {
            Verdict::Ask
        } else if any("coalesce") || any("defer_until") {
            Verdict::Defer
        } else {
            Verdict::Drop
        };

        let oldest_seen = events
            .iter()
            .map(|e| e.seen_at)
            .min()
            .unwrap_or(now.unix_secs());
        let oldest_event_at = input
            .events
            .iter()
            .map(|e| e.at.as_second())
            .min()
            .unwrap_or(now.unix_secs());
        let cap_until = oldest_event_at
            .min(oldest_seen)
            .saturating_add(self.config.digest_after_secs);

        let hold_until = match verdict {
            Verdict::Defer => self
                .engine
                .list_pending_buckets(&scope)
                .ok()
                .and_then(|buckets| {
                    buckets
                        .into_iter()
                        .find(|b| b.target.as_str() == target)
                        .map(|b| {
                            b.opened_at
                                .unix_secs()
                                .saturating_add(self.config.digest_after_secs)
                                .min(b.max_wait_at.unix_secs())
                        })
                })
                .unwrap_or_else(|| {
                    now.unix_secs()
                        .saturating_add(self.config.voc.default_defer_secs)
                })
                .min(cap_until),
            Verdict::Drop => cap_until,
            Verdict::Wake | Verdict::Ask => now.unix_secs(),
        };

        let mut override_reason = None;
        let applied = match self.config.mode {
            WakeMode::Off | WakeMode::Shadow => Applied::Wake,
            WakeMode::Active => {
                let always: Vec<&str> = events
                    .iter()
                    .filter(|e| self.config.always_wake_kinds.contains(&e.kind))
                    .map(|e| e.kind.as_str())
                    .collect();
                match verdict {
                    Verdict::Wake => Applied::Wake,
                    Verdict::Ask if always.is_empty() => Applied::Ask,
                    Verdict::Defer | Verdict::Drop
                        if always.is_empty() && hold_until > now.unix_secs() =>
                    {
                        Applied::Hold { until: hold_until }
                    }
                    _ => {
                        override_reason = Some(if always.is_empty() {
                            "the hold has run out".to_owned()
                        } else {
                            format!("always wakes for `{}`", always.join("`, `"))
                        });
                        Applied::Wake
                    }
                }
            }
        };

        let mut leases: Vec<String> = events.iter().filter_map(|e| e.lease.clone()).collect();
        if !matches!(applied, Applied::Hold { .. }) {
            leases.extend(self.due.remove(&target).unwrap_or_default());
        }

        let min_offset = events
            .iter()
            .map(|e| e.offset)
            .fold(f64::INFINITY, f64::min);
        let quiet_penalty = if input.quiet {
            self.config.voc.quiet_hours_penalty
        } else {
            0.0
        };
        let measured_cost = cost - self.config.voc.base_cost - quiet_penalty
            + if min_offset.is_finite() {
                min_offset
            } else {
                0.0
            };

        let first = input.events.first().map_or(0, |e| e.id);
        let last = input.events.last().map_or(0, |e| e.id);
        let receipt = GateReceipt {
            receipt_id: format!("{}-{first}-{last}-{}", input.room.get(), input.events.len()),
            room_id: input.room.get(),
            at: now.unix_secs(),
            mode: self.config.mode,
            verdict,
            applied,
            override_reason,
            benefit: events.iter().map(|e| e.benefit).sum(),
            measured_cost,
            base_cost: self.config.voc.base_cost,
            quiet: input.quiet,
            bucket_due,
            events,
            leases,
        };
        if !matches!(applied, Applied::Hold { .. }) {
            self.pending.insert(input.room.get(), receipt.clone());
        }
        receipt
    }

    /// The room's last decided batch woke as `message`: its outcome will come back with that
    /// message id. The receipt id, if a batch of the room's was waiting to wake.
    pub fn posted(&mut self, room: RoomId, message: MessageId) -> Option<String> {
        self.posted_with_ask(room, message, false)
    }

    /// Like [`Self::posted`], recording whether the wake went out with Ask framing.
    pub fn posted_with_ask(
        &mut self,
        room: RoomId,
        message: MessageId,
        asked: bool,
    ) -> Option<String> {
        let receipt = self.pending.remove(&room.get())?;
        let sources: BTreeSet<String> = receipt.events.iter().map(|e| e.source.clone()).collect();
        let id = receipt.receipt_id.clone();
        self.posted.insert(
            message.get(),
            Posted {
                receipt_id: receipt.receipt_id,
                sources: sources.into_iter().collect(),
                leases: receipt.leases,
                asked: asked || receipt.applied == Applied::Ask,
                at: receipt.at,
            },
        );
        Some(id)
    }

    /// The turn of `message` ended with `outcome` at `at`: settles its leases and calibrates
    /// every source in its batch. The receipt id, if the message was a gated wake.
    pub fn outcome(
        &mut self,
        message: MessageId,
        outcome: Outcome,
        at: jiff::Timestamp,
    ) -> Option<String> {
        let posted = self.posted.remove(&message.get())?;
        let wanted = matches!(outcome, Outcome::Replied | Outcome::Worked);
        let label = match outcome {
            Outcome::Replied | Outcome::Worked => WakeOutcome::AckActed,
            Outcome::NoReply => WakeOutcome::AckNoReply,
            Outcome::Cut => return Some(posted.receipt_id),
        };
        let at = to_bunyan(at);
        let scope = ScopeId::new(SCOPE);
        let mut covered: BTreeSet<String> = BTreeSet::new();
        for lease in &posted.leases {
            let id = LeaseId::new(lease.as_str());
            if self.engine.claim_lease(&scope, &id, at, None).is_ok()
                && let Ok(done) = self.engine.commit_outcome(&scope, &id, label, at)
            {
                covered.extend(
                    done.updated_sources
                        .iter()
                        .map(|s| s.source.as_str().to_owned()),
                );
            }
        }
        for source in posted.sources.iter().filter(|s| !covered.contains(*s)) {
            let src = SourceKey::new(source.as_str());
            if posted.asked {
                drop(self.engine.commit_ask_answer(&scope, &src, wanted, at));
            } else {
                drop(self.engine.record_observed_outcome(&scope, &src, label, at));
            }
        }
        Some(posted.receipt_id)
    }

    /// Forgets what is older than three days (events read, unanswered wakes, signals).
    pub fn prune(&mut self, now: jiff::Timestamp) {
        let cutoff = now.as_second() - REMEMBER_SECS;
        self.seen.retain(|_, e| e.seen_at >= cutoff);
        self.posted.retain(|_, p| p.at >= cutoff);
        self.pending.retain(|_, r| r.at >= cutoff);
        self.engine
            .store_mut()
            .prune(Timestamp::from_unix_secs(cutoff));
    }

    fn math_of(
        &self,
        event: &GateEvent,
        source: String,
        receipt: &IngestReceipt,
        cost: f64,
        now: Timestamp,
    ) -> EventMath {
        let c = &receipt.classification;
        let benefit = receipt.effective_p
            * delay_loss(
                c.expected_stakes,
                self.config.voc.eval_delay_secs,
                c.decay_tau_secs,
            );
        let (decision, reason) = match &receipt.decision {
            WakeDecision::WakeNow { net_value, .. } => {
                ("wake_now", format!("net value {net_value:.3} ≥ 0"))
            }
            WakeDecision::Ask { reason, .. } => ("ask", reason.clone()),
            WakeDecision::Coalesce {
                accumulated_benefit,
                wake_threshold,
                ..
            } => (
                "coalesce",
                format!("bucket {accumulated_benefit:.3} < threshold {wake_threshold:.3}"),
            ),
            WakeDecision::DeferUntil { reason, .. } => ("defer_until", reason.clone()),
            WakeDecision::Drop { reason } => ("drop", reason.clone()),
        };
        EventMath {
            event_id: event.id,
            kind: event.kind.clone(),
            source,
            decision: decision.to_owned(),
            p: receipt.effective_p,
            alpha: receipt.addressed_p,
            stakes: c.expected_stakes,
            benefit,
            cost,
            offset: receipt.threshold_offset,
            reason,
            seen_at: now.unix_secs(),
            lease: receipt
                .lease
                .as_ref()
                .map(|l| l.lease_id.as_str().to_owned()),
        }
    }
}

fn fail_open(event: &GateEvent, source: String, cost: f64, now: Timestamp, why: &str) -> EventMath {
    EventMath {
        event_id: event.id,
        kind: event.kind.clone(),
        source,
        decision: "fail_open".to_owned(),
        p: 0.0,
        alpha: 0.0,
        stakes: 0.0,
        benefit: 0.0,
        cost,
        offset: 0.0,
        reason: format!("the engine could not read it ({why}): wake as before"),
        seen_at: now.unix_secs(),
        lease: None,
    }
}

/// A jiff instant as a `opensecond-wake` timestamp (whole seconds).
#[must_use]
pub fn to_bunyan(at: jiff::Timestamp) -> Timestamp {
    Timestamp::from_unix_secs(at.as_second())
}

/// The target of a room, as `opensecond-wake` names it.
#[must_use]
pub fn target_of(room: RoomId) -> TargetId {
    TargetId::new(target_key(room))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: i64) -> jiff::Timestamp {
        jiff::Timestamp::from_second(1_796_900_000 + secs).expect("valid")
    }

    fn batch(room: i64, first_id: i64, kinds: &[&str], now: i64) -> GateInput {
        GateInput {
            room: RoomId::new(room),
            events: kinds
                .iter()
                .enumerate()
                .map(|(i, k)| GateEvent {
                    id: first_id + i64::try_from(i).expect("small"),
                    kind: (*k).to_owned(),
                    text: format!("{k} event"),
                    at: at(now),
                })
                .collect(),
            now: at(now),
            wakes_last_hour: 0,
            quiet: false,
        }
    }

    #[test]
    fn default_mode_is_active() {
        assert_eq!(WakeMode::default(), WakeMode::Active);
        assert_eq!(GateConfig::default().mode, WakeMode::Active);
    }

    #[test]
    fn shadow_always_wakes_and_learns_from_the_real_outcome() {
        let mut gate = Gate::new(
            GateConfig {
                mode: WakeMode::Shadow,
                ..GateConfig::default()
            },
            None,
        );
        let input = batch(1, 10, &["recheck"], 0);
        let receipt = gate.decide(&input);
        assert_eq!(receipt.mode, WakeMode::Shadow);
        assert_eq!(receipt.applied, Applied::Wake);
        assert_ne!(
            receipt.verdict,
            Verdict::Wake,
            "a recheck alone is not worth a turn"
        );
        assert_eq!(
            gate.posted(RoomId::new(1), MessageId::new(500)).as_deref(),
            Some(receipt.receipt_id.as_str())
        );
        let before = gate.sources()[0].acted;
        assert_eq!(
            gate.outcome(MessageId::new(500), Outcome::Replied, at(30)),
            Some(receipt.receipt_id)
        );
        assert_eq!(gate.sources()[0].acted, before + 1);
        assert!(
            gate.outcome(MessageId::new(500), Outcome::Replied, at(31))
                .is_none()
        );
    }

    #[test]
    fn active_holds_noise_but_always_wakes_for_appointments() {
        let config = GateConfig {
            mode: WakeMode::Active,
            ..GateConfig::default()
        };
        let mut gate = Gate::new(config, None);
        let noise = gate.decide(&batch(1, 10, &["recheck", "rollup"], 0));
        assert!(matches!(noise.applied, Applied::Hold { .. }), "{noise:?}");
        let checkin = gate.decide(&batch(1, 20, &["recheck", "checkin"], 60));
        assert_eq!(checkin.applied, Applied::Wake);
        assert!(checkin.override_reason.is_some() || checkin.verdict == Verdict::Wake);
    }

    #[test]
    fn same_batch_gets_the_same_receipt_id_and_events_are_read_once() {
        let mut gate = Gate::new(GateConfig::default(), None);
        let a = gate.decide(&batch(3, 7, &["thread", "check"], 0));
        let b = gate.decide(&batch(3, 7, &["thread", "check"], 30));
        assert_eq!(a.receipt_id, b.receipt_id);
        assert_eq!(a.events, b.events);
    }

    #[test]
    fn snapshot_round_trips_calibration() {
        let mut gate = Gate::new(GateConfig::default(), None);
        let r = gate.decide(&batch(1, 1, &["thread"], 0));
        assert!(gate.posted(RoomId::new(1), MessageId::new(9)).is_some());
        assert_eq!(r.applied, Applied::Wake);
        gate.outcome(MessageId::new(9), Outcome::NoReply, at(10));
        let restored = Gate::new(GateConfig::default(), Some(gate.snapshot()));
        assert_eq!(restored.sources(), gate.sources());
    }

    #[test]
    fn digest_after_secs_cap_releases_held_batch_after_six_hours() {
        let mut gate = Gate::new(GateConfig::default(), None);
        let mut b = batch(4, 100, &["recheck"], 0);
        let initial = gate.decide(&b);
        assert!(
            matches!(
                initial.applied,
                Applied::Hold { until } if until == at(6 * 3_600).as_second()
            ),
            "{initial:?}"
        );
        // Before 6h, still held; at 6h (digest_after_secs elapsed), released to wake.
        b.now = at(3_600);
        assert!(matches!(gate.decide(&b).applied, Applied::Hold { .. }));
        b.now = at(6 * 3_600);
        let released = gate.decide(&b);
        assert_eq!(released.applied, Applied::Wake);
        assert_eq!(
            released.override_reason.as_deref(),
            Some("the hold has run out")
        );

        // When quiet-hours Defer exceeds a configured digest_after_secs cap, the cap bounds it.
        gate.reconfigure(GateConfig {
            digest_after_secs: 3_600,
            ..GateConfig::default()
        });
        let mut quiet_batch = batch(5, 200, &["thread"], 0);
        quiet_batch.quiet = true;
        let held = gate.decide(&quiet_batch);
        assert!(
            matches!(
                held.applied,
                Applied::Hold { until } if until <= at(3_600).as_second()
            ),
            "{held:?}"
        );
        quiet_batch.now = at(3_600);
        let flush = gate.decide(&quiet_batch);
        assert_eq!(flush.applied, Applied::Wake);
        assert_eq!(
            flush.override_reason.as_deref(),
            Some("the hold has run out")
        );
    }

    #[test]
    fn ask_outcome_updates_source_calibration() {
        let mut gate = Gate::new(GateConfig::default(), None);
        // `important` starts slightly above `act_threshold` (0.19 > 0.167); one NO_REPLY lowers
        // `p` to 0.152 <= 0.167 while keeping `alpha = 0.55 > ask_threshold` (0.50), triggering Ask.
        let seed = gate.decide(&batch(2, 49, &["important"], 0));
        assert_eq!(seed.applied, Applied::Wake);
        gate.posted(RoomId::new(2), MessageId::new(699));
        gate.outcome(MessageId::new(699), Outcome::NoReply, at(10));

        let ask = gate.decide(&batch(2, 50, &["important"], 20));
        assert_eq!(ask.verdict, Verdict::Ask);
        assert_eq!(ask.applied, Applied::Ask);
        assert_eq!(
            gate.posted_with_ask(RoomId::new(2), MessageId::new(700), true)
                .as_deref(),
            Some(ask.receipt_id.as_str())
        );
        assert_eq!(
            gate.outcome(MessageId::new(700), Outcome::NoReply, at(30)),
            Some(ask.receipt_id)
        );
        let stats = gate
            .sources()
            .into_iter()
            .find(|s| s.source.as_str() == "room:2/important")
            .expect("ask source tracked");
        assert_eq!(stats.no_reply, 2);

        // With higher ask_effort (0.25 act threshold), a worked Ask records acted=1 across snapshot.
        gate.reconfigure(GateConfig {
            ask: AskConfig {
                ask_effort: 4.5,
                min_stakes: 2.0,
                ..AskConfig::enabled()
            },
            ..GateConfig::default()
        });
        let ask2 = gate.decide(&batch(2, 51, &["important"], 60));
        assert_eq!(ask2.applied, Applied::Ask);
        gate.posted_with_ask(RoomId::new(2), MessageId::new(701), false);
        gate.outcome(MessageId::new(701), Outcome::Worked, at(80));
        let restored = Gate::new(GateConfig::default(), Some(gate.snapshot()));
        let after = restored
            .sources()
            .into_iter()
            .find(|s| s.source.as_str() == "room:2/important")
            .expect("ask source restored");
        assert_eq!(after.acted, 1);
        assert_eq!(after.no_reply, 2);
    }

    #[test]
    fn forgetting_decays_after_half_life_and_cusum_detects_shift() {
        let mut gate = Gate::new(
            GateConfig {
                mode: WakeMode::Shadow,
                ..GateConfig::default()
            },
            None,
        );
        let mut id = 1_000_i64;
        for step in 0..35_i64 {
            let t = 3_000 + step * 60;
            let msg = MessageId::new(20_000 + step);
            gate.decide(&batch(10, id, &["check"], t));
            id += 1;
            assert!(gate.posted(RoomId::new(10), msg).is_some());
            gate.outcome(msg, Outcome::NoReply, at(t + 10));
        }
        let stats_before = gate
            .sources()
            .into_iter()
            .find(|s| s.source.as_str() == "room:10/check")
            .expect("source exists");
        let eff_now = gate.effective_source(&stats_before, at(3_000 + 35 * 60));
        let eff_week_later = gate.effective_source(&stats_before, at(3_000 + 35 * 60 + 7 * 86_400));
        assert!(
            eff_week_later.effective_threshold_offset < eff_now.effective_threshold_offset * 0.55
        );
        assert!(eff_week_later.posterior_p > eff_now.posterior_p);

        for step in 0..10_i64 {
            let t = 6_000 + step * 60;
            let msg = MessageId::new(30_000 + step);
            gate.decide(&batch(10, id, &["check"], t));
            id += 1;
            assert!(gate.posted(RoomId::new(10), msg).is_some());
            gate.outcome(msg, Outcome::Replied, at(t + 10));
        }
        let drifted = gate
            .sources()
            .into_iter()
            .find(|s| s.source.as_str() == "room:10/check")
            .expect("drifted source exists");
        assert!(drifted.drift.change_points > 0, "{drifted:?}");
    }
}
