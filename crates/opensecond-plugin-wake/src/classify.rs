//! OpenSecond's events as `opensecond-wake` signals: one source per room and event kind, and a
//! Tier 1 classifier that reads the kind.
//!
//! Every event the wake rule batches has a kind (`[thread]`, `[recheck]`, `[ask]`, ...). The
//! kind says most of what a cheap gate can know before a model reads the text: how likely the
//! assistant is to act on it, whether it needs someone at all (`α`), and how fast waiting
//! costs. [`KIND_PRIORS`] holds those per kind. The action rates are what the assistant did
//! with each kind over a week of real event wakes (replied or `NO_REPLY`); they are only
//! priors, worth [`opensecond_wake::CalibrationConfig::prior_strength`] pseudo-counts, and
//! calibration takes over per room and kind from the first outcomes.

use opensecond_core::RoomId;
use opensecond_wake::{
    CategoryDistribution, ChannelKind, KnownContext, Signal, SignalClassifier, Tier1Estimate,
    Timestamp,
};

/// The `opensecond-wake` scope OpenSecond's signals live in. It is the name the saved calibration and
/// source stats are kept under, so it stays `emberhut` (its name before the rename): a stored
/// identifier, not branding. Changing it orphans every learned stat.
pub const SCOPE: &str = "emberhut";

/// What a gate can know of an event kind before reading it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KindPrior {
    /// The event kind.
    pub kind: &'static str,
    /// Prior probability that waking for it leads to a reply (the week's measured rate).
    pub action_p: f64,
    /// Mass on `ActionRequired`: it needs someone.
    pub action_required: f64,
    /// Mass on `Critical`.
    pub critical: f64,
    /// Urgency in `[0, 1]` (maps to the delay-loss timescale).
    pub urgency: f64,
}

/// Priors per kind; [`DEFAULT_PRIOR`] for any other.
pub const KIND_PRIORS: &[KindPrior] = &[
    prior("ask", 0.86, 0.80, 0.05, 0.80),
    prior("urgent", 0.60, 0.50, 0.40, 0.95),
    prior("work", 0.90, 0.70, 0.00, 0.60),
    prior("routine", 0.84, 0.50, 0.00, 0.40),
    prior("room", 0.67, 0.50, 0.00, 0.60),
    prior("thread", 0.46, 0.45, 0.00, 0.50),
    prior("checkin", 0.35, 0.40, 0.00, 0.50),
    prior("stalled", 0.25, 0.35, 0.00, 0.50),
    prior("check", 0.24, 0.25, 0.00, 0.40),
    prior("important", 0.19, 0.50, 0.05, 0.60),
    prior("messages", 0.08, 0.15, 0.00, 0.40),
    prior("recheck", 0.05, 0.10, 0.00, 0.20),
    prior("rollup", 0.05, 0.05, 0.00, 0.10),
];

/// The prior of a kind not in [`KIND_PRIORS`].
pub const DEFAULT_PRIOR: KindPrior = prior("", 0.30, 0.25, 0.00, 0.40);

const fn prior(
    kind: &'static str,
    action_p: f64,
    action_required: f64,
    critical: f64,
    urgency: f64,
) -> KindPrior {
    KindPrior {
        kind,
        action_p,
        action_required,
        critical,
        urgency,
    }
}

/// The prior for `kind`.
#[must_use]
pub fn kind_prior(kind: &str) -> KindPrior {
    KIND_PRIORS
        .iter()
        .find(|p| p.kind == kind)
        .copied()
        .unwrap_or(DEFAULT_PRIOR)
}

/// The calibration source of `kind` events in `room`: `room:<id>/<kind>`.
#[must_use]
pub fn source_key(room: RoomId, kind: &str) -> String {
    format!("room:{}/{kind}", room.get())
}

/// The wake target of `room`: `room:<id>`.
#[must_use]
pub fn target_key(room: RoomId) -> String {
    format!("room:{}", room.get())
}

/// The kind encoded in a signal's id (`<event id>:<kind>`), if any.
fn kind_of(signal: &Signal) -> &str {
    signal
        .id
        .as_str()
        .split_once(':')
        .map_or("", |(_, kind)| kind)
}

/// An event as a `opensecond-wake` signal. Every event goes through Tier 1 (a group message with
/// no mention), where [`KindClassifier`] reads its kind.
#[must_use]
pub fn signal_of(room: RoomId, event_id: i64, kind: &str, text: &str, at: Timestamp) -> Signal {
    let summary: String = text.chars().take(240).collect();
    Signal::new(
        SCOPE,
        format!("{event_id}:{kind}"),
        target_key(room),
        source_key(room, kind),
        ChannelKind::GroupMention,
        at,
        summary,
    )
    .with_context(KnownContext::default())
}

/// The Tier 1 classifier: a table lookup on the event kind.
#[derive(Clone, Copy, Debug, Default)]
pub struct KindClassifier;

impl SignalClassifier for KindClassifier {
    fn classify(&self, signal: &Signal) -> Option<Tier1Estimate> {
        let p = kind_prior(kind_of(signal));
        let rest = (1.0 - p.action_required - p.critical).max(0.0);
        Some(Tier1Estimate {
            choice: CategoryDistribution {
                noise: rest * 0.3,
                fyi: rest * 0.5,
                coordination: rest * 0.2,
                action_required: p.action_required,
                critical: p.critical,
            },
            urgency_score: p.urgency,
            action_needed_prob: p.action_p,
            rationale: if p.kind.is_empty() {
                "event kind without a prior: default".to_owned()
            } else {
                format!("event kind `{}`", p.kind)
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use opensecond_wake::{CascadeConfig, classify_signal};

    use super::*;

    #[test]
    fn every_event_reaches_tier_one_with_its_kind() {
        let t = Timestamp::from_unix_secs(1_796_900_000);
        let s = signal_of(RoomId::new(1), 42, "recheck", "Recheck T-1", t);
        assert_eq!(s.source.as_str(), "room:1/recheck");
        let c = classify_signal(&s, &KindClassifier, &CascadeConfig::default());
        assert!((c.action_likelihood - 0.05).abs() < 1e-9);
        assert!(c.suppress_reason.is_none());
        let ask = signal_of(RoomId::new(1), 43, "ask", "Owner asks", t);
        let c_ask = classify_signal(&ask, &KindClassifier, &CascadeConfig::default());
        assert!(c_ask.expected_stakes > c.expected_stakes);
        let other = signal_of(RoomId::new(2), 44, "new_kind", "?", t);
        let c_other = classify_signal(&other, &KindClassifier, &CascadeConfig::default());
        assert!((c_other.action_likelihood - 0.30).abs() < 1e-9);
    }
}
