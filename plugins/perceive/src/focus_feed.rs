//! In-process hand-off of each observed turn's calibrated Focus cues (`FanOutPackets::focus`)
//! to one consumer — the Focus plugin, wired by the host — without either plugin crate
//! depending on the other.
//!
//! `after_turn` pushes one [`PerceiveFocusSignal`] per observed prompt message (an
//! [`PerceiveFocusVerdict::Unavailable`] one when the backend failed or timed out), and
//! [`PerceiveFocusFeed::wait_for`] waits for the signal of a given message, bounded by a
//! timeout, so a consumer never blocks on a turn Perceive will not lift.

use std::collections::VecDeque;
use std::time::Duration;

use opensecond_core::{MessageId, RoomId};
use tokio::time::Instant;

use crate::backend::BackendKind;
use crate::service::PerceiveService;

/// Signals kept for late consumers; older ones fall off.
pub(crate) const FOCUS_FEED_CAPACITY: usize = 64;

/// Perceive's calibrated 3-way cascade outcome for one turn, as Focus reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerceiveFocusVerdict {
    /// The local parse passed every semantic, margin and span check.
    Accept,
    /// Very low confidence: nothing about the turn should change Focus state.
    Abstain,
    /// Borderline: a stronger structured extractor should decide.
    Escalate,
    /// The backend failed or timed out on this turn.
    Unavailable,
}

/// The Focus-facing part of one Perceive decision.
#[derive(Clone, Debug, PartialEq)]
pub struct PerceiveFocusSignal {
    /// Room the turn was posted in.
    pub room: RoomId,
    /// The prompt message the decision is about.
    pub message_id: MessageId,
    /// Cascade outcome.
    pub verdict: PerceiveFocusVerdict,
    /// Perceived speech act (`inform`, `request`, `backchannel`, `question`, ...).
    pub dialogue_act: Option<String>,
    /// Topic keywords and anchor tokens the model lifted.
    pub topic_cues: Vec<String>,
    /// The message reads as a confirmation, commitment, cancellation or rejection.
    pub step_completion_cue: bool,
    /// Urgent tone or a cancellation: a possible stack interruption.
    pub interruption_cue: bool,
    /// Calibrated confidence in `[0, 1]`.
    pub calibrated_confidence: f64,
}

impl PerceiveFocusSignal {
    pub(crate) fn unavailable(room: RoomId, message_id: MessageId) -> Self {
        Self {
            room,
            message_id,
            verdict: PerceiveFocusVerdict::Unavailable,
            dialogue_act: None,
            topic_cues: Vec::new(),
            step_completion_cue: false,
            interruption_cue: false,
            calibrated_confidence: 0.0,
        }
    }

    pub(crate) fn from_decision(
        room: RoomId,
        message_id: MessageId,
        decision: &opensecond_perceive::PerceptionDecision,
    ) -> Self {
        let verdict = match decision.cascade_action {
            opensecond_perceive::CascadeAction::AcceptLocal => PerceiveFocusVerdict::Accept,
            opensecond_perceive::CascadeAction::Escalate { .. } => PerceiveFocusVerdict::Escalate,
            opensecond_perceive::CascadeAction::Abstain { .. } => PerceiveFocusVerdict::Abstain,
        };
        let focus = &decision.fan_out.focus;
        Self {
            room,
            message_id,
            verdict,
            dialogue_act: focus.dialogue_act.map(|act| act.as_str().to_owned()),
            topic_cues: focus.topic_cues.clone(),
            step_completion_cue: focus.step_completion_cue,
            interruption_cue: focus.interruption_cue,
            calibrated_confidence: decision.calibrated_confidence.clamp(0.0, 1.0),
        }
    }
}

/// Entry pushed on the grounding feed for every observed turn (`packet: None` when the turn
/// abstained, escalated, failed, or emitted no mentions, so consumers wake up immediately).
#[derive(Clone, Debug)]
pub(crate) struct GroundFeedEntry {
    pub(crate) message_id: MessageId,
    pub(crate) packet: Option<opensecond_plugin_sdk::GroundingPacket>,
}

/// Something a feed holds, one per message.
pub(crate) trait FeedItem {
    fn message_id(&self) -> MessageId;
}

impl FeedItem for PerceiveFocusSignal {
    fn message_id(&self) -> MessageId {
        self.message_id
    }
}

impl FeedItem for GroundFeedEntry {
    fn message_id(&self) -> MessageId {
        self.message_id
    }
}

/// Bounded queue of recent items (one per message) plus a wake-up for waiters.
#[derive(Debug)]
pub(crate) struct MessageFeed<T> {
    queue: std::sync::Mutex<VecDeque<T>>,
    notify: tokio::sync::Notify,
}

impl<T> Default for MessageFeed<T> {
    fn default() -> Self {
        Self {
            queue: std::sync::Mutex::new(VecDeque::new()),
            notify: tokio::sync::Notify::new(),
        }
    }
}

/// Perceive's per-turn Focus signals.
pub(crate) type FocusFeedState = MessageFeed<PerceiveFocusSignal>;

impl<T: FeedItem> MessageFeed<T> {
    pub(crate) fn push(&self, signal: T) {
        {
            let mut queue = self
                .queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            queue.retain(|s| s.message_id() != signal.message_id());
            queue.push_back(signal);
            while queue.len() > FOCUS_FEED_CAPACITY {
                queue.pop_front();
            }
        }
        self.notify.notify_waiters();
    }

    fn take(&self, message_id: MessageId) -> Option<T> {
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let index = queue.iter().position(|s| s.message_id() == message_id)?;
        queue.remove(index)
    }

    pub(crate) async fn wait_for(&self, message_id: MessageId, timeout: Duration) -> Option<T> {
        self.wait_with(message_id, timeout, Self::take).await
    }

    /// Like [`Self::wait_for`], but leaves the signal on the feed for its consumer.
    pub(crate) async fn observe(&self, message_id: MessageId, timeout: Duration) -> Option<T>
    where
        T: Clone,
    {
        self.wait_with(message_id, timeout, Self::peek).await
    }

    fn peek(&self, message_id: MessageId) -> Option<T>
    where
        T: Clone,
    {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|s| s.message_id() == message_id)
            .cloned()
    }

    async fn wait_with(
        &self,
        message_id: MessageId,
        timeout: Duration,
        get: impl Fn(&Self, MessageId) -> Option<T>,
    ) -> Option<T> {
        let deadline = Instant::now() + timeout;
        loop {
            let notified = self.notify.notified();
            let mut notified = std::pin::pin!(notified);
            notified.as_mut().enable();
            if let Some(signal) = get(self, message_id) {
                return Some(signal);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            if tokio::time::timeout(left, notified).await.is_err() {
                return get(self, message_id);
            }
        }
    }
}

/// Read handle on Perceive's per-turn Focus signals, handed to the Focus plugin by the host.
#[derive(Clone, Debug)]
pub struct PerceiveFocusFeed {
    service: PerceiveService,
}

impl PerceiveFocusFeed {
    pub(crate) const fn new(service: PerceiveService) -> Self {
        Self { service }
    }

    /// Whether Perceive observes turns with a live backend and a loaded calibration, so a
    /// signal will follow every turn.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        let (observe, kind, calibrated) = self.service.focus_readiness();
        observe && kind != BackendKind::Disabled && calibrated
    }

    /// Whether Perceive is configured to observe turns with a live backend (calibration optional).
    #[must_use]
    pub fn can_observe(&self) -> bool {
        self.service.can_observe()
    }

    /// Reads an already-published signal for `message_id` without waiting.
    #[must_use]
    pub fn peek(&self, message_id: MessageId) -> Option<PerceiveFocusSignal> {
        self.service.focus_feed_state().peek(message_id)
    }

    /// Evaluates `message_id` in `room` immediately (deduplicated against `after_turn`).
    ///
    /// # Errors
    ///
    /// Returns [`opensecond_plugin_sdk::PluginError`] if the turn could not be read or finalized.
    pub async fn observe_message(
        &self,
        room: RoomId,
        message_id: MessageId,
        at: jiff::Timestamp,
    ) -> Result<(), opensecond_plugin_sdk::PluginError> {
        self.service
            .observe_turn_message(room, message_id, at)
            .await
    }

    /// How long one inference may take before Perceive gives up on a turn.
    #[must_use]
    pub fn inference_timeout(&self) -> Duration {
        self.service.inference_timeout()
    }

    /// Waits up to `timeout` for the signal about `message_id` and reads it, leaving it on the
    /// feed for its one consumer: how a second reader (the `listen` participation mode's
    /// relevance gate, ADR 0045) sees the same signal.
    pub async fn observe(
        &self,
        message_id: MessageId,
        timeout: Duration,
    ) -> Option<PerceiveFocusSignal> {
        self.service
            .focus_feed_state()
            .observe(message_id, timeout)
            .await
    }

    /// Waits up to `timeout` for the signal about `message_id`, taking it off the feed.
    pub async fn wait_for(
        &self,
        message_id: MessageId,
        timeout: Duration,
    ) -> Option<PerceiveFocusSignal> {
        self.service
            .focus_feed_state()
            .wait_for(message_id, timeout)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(id: i64) -> PerceiveFocusSignal {
        PerceiveFocusSignal {
            room: RoomId::new(1),
            message_id: MessageId::new(id),
            verdict: PerceiveFocusVerdict::Accept,
            dialogue_act: Some("request".to_owned()),
            topic_cues: vec!["invoice".to_owned()],
            step_completion_cue: false,
            interruption_cue: false,
            calibrated_confidence: 0.9,
        }
    }

    #[tokio::test]
    async fn observing_leaves_the_signal_for_its_consumer() {
        let state = FocusFeedState::default();
        state.push(signal(3));
        let seen = state
            .observe(MessageId::new(3), Duration::from_millis(10))
            .await;
        assert_eq!(seen.map(|s| s.message_id), Some(MessageId::new(3)));
        let taken = state
            .wait_for(MessageId::new(3), Duration::from_millis(10))
            .await;
        assert!(taken.is_some(), "still there for the consumer");
        assert!(
            state
                .observe(MessageId::new(3), Duration::from_millis(10))
                .await
                .is_none()
        );
    }

    #[tokio::test]
    async fn waiter_receives_a_signal_pushed_after_it_started_waiting() {
        let state = std::sync::Arc::new(FocusFeedState::default());
        let pusher = std::sync::Arc::clone(&state);
        let handle = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            pusher.push(signal(7));
        });
        let got = state
            .wait_for(MessageId::new(7), Duration::from_secs(2))
            .await;
        handle.await.unwrap();
        assert_eq!(got.map(|s| s.message_id), Some(MessageId::new(7)));
    }

    #[tokio::test]
    async fn waiting_for_an_unknown_message_times_out_cleanly() {
        let state = FocusFeedState::default();
        state.push(signal(1));
        let got = state
            .wait_for(MessageId::new(2), Duration::from_millis(30))
            .await;
        assert!(got.is_none());
    }

    #[test]
    fn feed_is_bounded() {
        let state = FocusFeedState::default();
        let capacity = i64::try_from(FOCUS_FEED_CAPACITY).unwrap();
        for id in 0..(capacity + 10) {
            state.push(signal(id));
        }
        assert!(state.take(MessageId::new(0)).is_none());
        assert!(state.take(MessageId::new(capacity + 9)).is_some());
    }
}
