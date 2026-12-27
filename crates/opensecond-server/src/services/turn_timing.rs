//! Passive per-stage turn waterfall tracepoints (`ftrace`-style observability).
//!
//! Each turn creates a single [`TurnTiming`] value at entry and attaches it to
//! [`crate::services::talk::LiveSink`]. Stages stamp monotonic checkpoints or record
//! explicit subprocess/RPC durations, and the turn emits one structured `tracing::info!`
//! line on target `opensecond::turn_timing` when it settles.
//!
//! Hot-path streaming callbacks (`mark_first_activity` and `mark_first_token`) guard
//! behind relaxed `AtomicBool` flags so subsequent deltas perform a single atomic load
//! without locking or querying the clock.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use opensecond_core::RoomId;
use tokio::time::Instant;

/// Mutable stage checkpoints protected by [`TurnTiming`]'s internal mutex.
#[derive(Debug, Default)]
struct TimingState {
    dequeued_at: Option<Instant>,
    hooks_done_at: Option<Instant>,
    envelope_done_at: Option<Instant>,
    /// Session-start + set-model duration already recorded when `mark_envelope_done` ran,
    /// subtracted so `envelope_ms` does not double-count cold starts that precede envelope assembly.
    pre_envelope_recorded: Duration,
    session_start: Duration,
    set_model: Duration,
    first_activity_at: Option<Instant>,
    first_token_at: Option<Instant>,
    cold_start: bool,
    model_switched: bool,
    hook_timeouts: u32,
    engine: Option<&'static str>,
    model: Option<String>,
}

/// Passive per-stage latency tracker for a single room turn.
#[derive(Debug)]
pub struct TurnTiming {
    room: RoomId,
    is_event: bool,
    started_at: Instant,
    first_activity_recorded: AtomicBool,
    first_token_recorded: AtomicBool,
    state: Mutex<TimingState>,
}

/// Point-in-time stage latency breakdown produced by [`TurnTiming::snapshot`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnTimingSnapshot {
    /// The room this turn ran in.
    pub room: RoomId,
    /// Whether the turn was a server-generated `Event:` turn.
    pub is_event: bool,
    /// Execution engine name (`"claude"`, `"acp"`, `"runner"`), when known.
    pub engine: Option<&'static str>,
    /// Resolved model name for the turn, when known.
    pub model: Option<String>,
    /// Milliseconds spent waiting in the room queue before execution started.
    pub queued_ms: u64,
    /// Milliseconds spent running pre-turn plugin hooks.
    pub hooks_ms: u64,
    /// Milliseconds spent preparing the session envelope and turn prompt.
    pub envelope_ms: u64,
    /// Accumulated milliseconds spent starting or dispatching the engine session.
    pub session_start_ms: u64,
    /// Accumulated milliseconds spent switching the session model (`session/set_model` or hut settings).
    pub set_model_ms: u64,
    /// Milliseconds from turn start until the first non-empty thought, tool, or activity event.
    pub first_activity_ms: Option<u64>,
    /// Milliseconds from turn start until the first non-empty reply text delta (TTFT).
    pub ttft_ms: Option<u64>,
    /// Total elapsed milliseconds from turn start to snapshot time.
    pub total_ms: u64,
    /// Whether the turn cold-started a fresh engine session.
    pub cold_start: bool,
    /// Whether the turn switched models on an existing session.
    pub model_switched: bool,
    /// Number of plugins that timed out during pre-turn hooks.
    pub hook_timeouts: u32,
}

impl TurnTiming {
    /// Creates a new turn timing tracker anchored at the current monotonic instant.
    #[must_use]
    pub fn new(room: RoomId, is_event: bool) -> Self {
        Self {
            room,
            is_event,
            started_at: Instant::now(),
            first_activity_recorded: AtomicBool::new(false),
            first_token_recorded: AtomicBool::new(false),
            state: Mutex::new(TimingState::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, TimingState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records the end of queue wait (`queued_ms`), set-once.
    pub fn mark_dequeued(&self) {
        let mut state = self.lock();
        state.dequeued_at.get_or_insert_with(Instant::now);
    }

    /// Records completion of pre-turn hooks (`hooks_ms`) and any plugin hook timeouts.
    pub fn mark_hooks_done(&self, timed_out_plugins: u32) {
        let mut state = self.lock();
        state.hooks_done_at.get_or_insert_with(Instant::now);
        state.hook_timeouts = state.hook_timeouts.saturating_add(timed_out_plugins);
    }

    /// Records completion of session envelope assembly (`envelope_ms`), set-once.
    pub fn mark_envelope_done(&self) {
        let mut state = self.lock();
        if state.envelope_done_at.is_none() {
            state.envelope_done_at = Some(Instant::now());
            state.pre_envelope_recorded = state.session_start.saturating_add(state.set_model);
        }
    }

    /// Records the execution engine (`"claude"`, `"acp"`, or `"runner"`).
    pub fn set_engine(&self, engine: &'static str) {
        self.lock().engine = Some(engine);
    }

    /// Records the resolved model identifier for the turn (ignoring empty strings).
    pub fn set_model(&self, model: impl Into<String>) {
        let model = model.into();
        if !model.is_empty() {
            self.lock().model = Some(model);
        }
    }

    /// Accumulates session startup/dispatch duration and latches `cold_start`.
    pub fn record_session_start(&self, duration: Duration, cold_start: bool) {
        let mut state = self.lock();
        state.session_start = state.session_start.saturating_add(duration);
        state.cold_start |= cold_start;
    }

    /// Accumulates model-switch duration and marks `model_switched = true`.
    pub fn record_set_model(&self, duration: Duration) {
        let mut state = self.lock();
        state.set_model = state.set_model.saturating_add(duration);
        state.model_switched = true;
    }

    /// Records the first non-empty thought, tool, or activity event (`first_activity_ms`), set-once.
    pub fn mark_first_activity(&self) {
        if self.first_activity_recorded.load(Ordering::Relaxed) {
            return;
        }
        if !self.first_activity_recorded.swap(true, Ordering::AcqRel) {
            let mut state = self.lock();
            state.first_activity_at = Some(Instant::now());
        }
    }

    /// Records the first non-empty reply text delta (`ttft_ms`), set-once.
    pub fn mark_first_token(&self) {
        if self.first_token_recorded.load(Ordering::Relaxed) {
            return;
        }
        if !self.first_token_recorded.swap(true, Ordering::AcqRel) {
            let mut state = self.lock();
            state.first_token_at = Some(Instant::now());
        }
    }

    /// Computes a consistent snapshot of all recorded stage durations.
    #[must_use]
    pub fn snapshot(&self) -> TurnTimingSnapshot {
        let now = Instant::now();
        let state = self.lock();

        let queued_ms = state.dequeued_at.map_or(0, |at| {
            duration_ms(at.saturating_duration_since(self.started_at))
        });

        let hooks_base = state.dequeued_at.unwrap_or(self.started_at);
        let hooks_ms = state.hooks_done_at.map_or(0, |at| {
            duration_ms(at.saturating_duration_since(hooks_base))
        });

        let envelope_base = state
            .hooks_done_at
            .or(state.dequeued_at)
            .unwrap_or(self.started_at);
        let envelope_ms = state.envelope_done_at.map_or(0, |at| {
            duration_ms(
                at.saturating_duration_since(envelope_base)
                    .saturating_sub(state.pre_envelope_recorded),
            )
        });

        let first_activity_ms = state
            .first_activity_at
            .map(|at| duration_ms(at.saturating_duration_since(self.started_at)));
        let ttft_ms = state
            .first_token_at
            .map(|at| duration_ms(at.saturating_duration_since(self.started_at)));

        TurnTimingSnapshot {
            room: self.room,
            is_event: self.is_event,
            engine: state.engine,
            model: state.model.clone(),
            queued_ms,
            hooks_ms,
            envelope_ms,
            session_start_ms: duration_ms(state.session_start),
            set_model_ms: duration_ms(state.set_model),
            first_activity_ms,
            ttft_ms,
            total_ms: duration_ms(now.saturating_duration_since(self.started_at)),
            cold_start: state.cold_start,
            model_switched: state.model_switched,
            hook_timeouts: state.hook_timeouts,
        }
    }

    /// Emits a single structured `tracing::info!` waterfall event for this turn.
    pub fn emit(&self, outcome: &'static str) {
        let snap = self.snapshot();
        tracing::info!(
            target: "opensecond::turn_timing",
            room = %snap.room,
            is_event = snap.is_event,
            engine = snap.engine.unwrap_or("unknown"),
            model = snap.model.as_deref().unwrap_or(""),
            outcome,
            queued_ms = snap.queued_ms,
            hooks_ms = snap.hooks_ms,
            envelope_ms = snap.envelope_ms,
            session_start_ms = snap.session_start_ms,
            set_model_ms = snap.set_model_ms,
            first_activity_ms = snap.first_activity_ms,
            ttft_ms = snap.ttft_ms,
            total_ms = snap.total_ms,
            cold_start = snap.cold_start,
            model_switched = snap.model_switched,
            hook_timeouts = snap.hook_timeouts,
            "turn timing waterfall"
        );
    }
}

fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use opensecond_api::live::{LiveStep, LiveStepKind, LiveStepStatus};
    use opensecond_core::RoomId;
    use tokio::time::advance;

    use super::TurnTiming;
    use crate::services::live::LiveHub;
    use crate::services::talk::LiveSink;

    #[tokio::test(start_paused = true)]
    async fn monotonic_stage_durations() {
        let timing = TurnTiming::new(RoomId::new(42), false);

        advance(Duration::from_millis(120)).await;
        timing.mark_dequeued();

        advance(Duration::from_millis(85)).await;
        timing.mark_hooks_done(0);

        advance(Duration::from_millis(35)).await;
        timing.mark_envelope_done();

        timing.record_session_start(Duration::from_millis(450), true);
        advance(Duration::from_millis(450)).await;

        timing.record_set_model(Duration::from_millis(90));
        advance(Duration::from_millis(90)).await;

        advance(Duration::from_millis(110)).await;
        timing.mark_first_activity();

        advance(Duration::from_millis(210)).await;
        timing.mark_first_token();

        advance(Duration::from_millis(300)).await;

        let snap = timing.snapshot();
        assert_eq!(snap.room, RoomId::new(42));
        assert!(!snap.is_event);
        assert_eq!(snap.queued_ms, 120);
        assert_eq!(snap.hooks_ms, 85);
        assert_eq!(snap.envelope_ms, 35);
        assert_eq!(snap.session_start_ms, 450);
        assert_eq!(snap.set_model_ms, 90);
        assert_eq!(snap.first_activity_ms, Some(890));
        assert_eq!(snap.ttft_ms, Some(1_100));
        assert_eq!(snap.total_ms, 1_400);
        assert!(snap.cold_start);
        assert!(snap.model_switched);
        assert_eq!(snap.hook_timeouts, 0);
        assert!(snap.first_activity_ms <= snap.ttft_ms);
        assert!(snap.ttft_ms <= Some(snap.total_ms));
    }

    #[tokio::test(start_paused = true)]
    async fn envelope_after_session_start_excludes_cold_start_duration() {
        let timing = TurnTiming::new(RoomId::MAIN, false);

        advance(Duration::from_millis(50)).await;
        timing.mark_dequeued();

        advance(Duration::from_millis(40)).await;
        timing.mark_hooks_done(0);

        // Claude/ACP start a cold session before assembling the session envelope.
        advance(Duration::from_millis(2_000)).await;
        timing.record_session_start(Duration::from_millis(2_000), true);

        advance(Duration::from_millis(25)).await;
        timing.mark_envelope_done();

        // A later retry calling mark_envelope_done does not overwrite the initial checkpoint.
        advance(Duration::from_millis(500)).await;
        timing.mark_envelope_done();

        let snap = timing.snapshot();
        assert_eq!(snap.queued_ms, 50);
        assert_eq!(snap.hooks_ms, 40);
        assert_eq!(snap.session_start_ms, 2_000);
        assert_eq!(snap.envelope_ms, 25);
        assert_eq!(snap.total_ms, 2_615);
    }

    #[tokio::test(start_paused = true)]
    async fn first_token_and_first_activity_are_set_once() {
        let timing = TurnTiming::new(RoomId::MAIN, false);

        advance(Duration::from_millis(100)).await;
        timing.mark_first_activity();

        advance(Duration::from_millis(150)).await;
        timing.mark_first_token();

        // Subsequent streaming chunks must not overwrite initial timestamps.
        advance(Duration::from_millis(500)).await;
        timing.mark_first_activity();
        timing.mark_first_token();

        advance(Duration::from_millis(250)).await;
        let snap = timing.snapshot();
        assert_eq!(snap.first_activity_ms, Some(100));
        assert_eq!(snap.ttft_ms, Some(250));
        assert_eq!(snap.total_ms, 1_000);
    }

    #[tokio::test(start_paused = true)]
    async fn session_start_and_set_model_flags_and_accumulation() {
        let timing = TurnTiming::new(RoomId::new(7), false);

        let initial = timing.snapshot();
        assert!(!initial.cold_start);
        assert!(!initial.model_switched);
        assert_eq!(initial.session_start_ms, 0);
        assert_eq!(initial.set_model_ms, 0);

        // Warm session reuse keeps cold_start = false.
        timing.record_session_start(Duration::ZERO, false);
        let warm = timing.snapshot();
        assert!(!warm.cold_start);
        assert_eq!(warm.session_start_ms, 0);

        // Cold restart latches cold_start = true and accumulates duration.
        timing.record_session_start(Duration::from_millis(320), true);
        timing.record_session_start(Duration::from_millis(180), false);
        timing.record_set_model(Duration::from_millis(75));
        timing.record_set_model(Duration::from_millis(25));

        let snap = timing.snapshot();
        assert!(snap.cold_start);
        assert!(snap.model_switched);
        assert_eq!(snap.session_start_ms, 500);
        assert_eq!(snap.set_model_ms, 100);
    }

    #[tokio::test(start_paused = true)]
    async fn metadata_fields_and_hook_timeouts() {
        let timing = TurnTiming::new(RoomId::new(99), true);
        assert_eq!(timing.snapshot().engine, None);
        assert_eq!(timing.snapshot().model, None);
        assert!(timing.snapshot().is_event);

        timing.set_engine("acp");
        timing.set_model("claude-sonnet-4-6");
        timing.set_model("");
        advance(Duration::from_millis(30)).await;
        timing.mark_hooks_done(2);

        let snap = timing.snapshot();
        assert_eq!(snap.room, RoomId::new(99));
        assert!(snap.is_event);
        assert_eq!(snap.engine, Some("acp"));
        assert_eq!(snap.model.as_deref(), Some("claude-sonnet-4-6"));
        assert_eq!(snap.hooks_ms, 30);
        assert_eq!(snap.hook_timeouts, 2);
        assert_eq!(snap.first_activity_ms, None);
        assert_eq!(snap.ttft_ms, None);

        timing.emit("replied");
    }

    #[tokio::test(start_paused = true)]
    async fn live_sink_hooks_first_activity_and_first_token() {
        let room = RoomId::new(11);
        let timing = Arc::new(TurnTiming::new(room, false));
        let sink = LiveSink::new(LiveHub::default(), room).with_timing(Arc::clone(&timing));

        // Empty deltas and empty activity calls must not record checkpoints.
        advance(Duration::from_millis(20)).await;
        sink.think_delta("", None);
        sink.activity(None, &[], &[]);
        sink.text_delta("");
        sink.writing("");
        let empty = sink.timing().snapshot();
        assert_eq!(empty.first_activity_ms, None);
        assert_eq!(empty.ttft_ms, None);

        // First non-empty thinking delta stamps first_activity_ms once.
        advance(Duration::from_millis(30)).await;
        sink.think_delta("Planning next step", None);

        // Subsequent activity step does not overwrite first_activity_ms.
        advance(Duration::from_millis(40)).await;
        sink.activity(
            Some("Running tests".to_owned()),
            &[LiveStep {
                id: "step-1".to_owned(),
                kind: LiveStepKind::Tool,
                label: "cargo test".to_owned(),
                detail: None,
                status: LiveStepStatus::Running,
            }],
            &[],
        );

        // First non-empty reply text delta stamps ttft_ms once.
        advance(Duration::from_millis(60)).await;
        sink.text_delta("Hello");

        // Subsequent text deltas and writing calls do not overwrite ttft_ms.
        advance(Duration::from_millis(100)).await;
        sink.text_delta(", world");
        sink.writing("Hello, world");

        let snap = timing.snapshot();
        assert_eq!(snap.first_activity_ms, Some(50));
        assert_eq!(snap.ttft_ms, Some(150));
        assert_eq!(snap.total_ms, 250);

        // Verify `activity` (steps-only) and `writing` independently stamp checkpoints too.
        let timing2 = Arc::new(TurnTiming::new(room, false));
        let sink2 = LiveSink::new(LiveHub::default(), room).with_timing(Arc::clone(&timing2));
        advance(Duration::from_millis(15)).await;
        sink2.activity(
            None,
            &[LiveStep {
                id: "step-2".to_owned(),
                kind: LiveStepKind::Tool,
                label: "Reading file".to_owned(),
                detail: None,
                status: LiveStepStatus::Running,
            }],
            &[],
        );
        advance(Duration::from_millis(25)).await;
        sink2.writing("Done.");
        let snap2 = timing2.snapshot();
        assert_eq!(snap2.first_activity_ms, Some(15));
        assert_eq!(snap2.ttft_ms, Some(40));
    }
}
