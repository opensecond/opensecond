//! The Lab's view of Perceive (developer mode): the math behind each kept decision, the
//! cascade thresholds in effect, and a pure replay of the 3-way cascade under other
//! thresholds.
//!
//! Everything here is zero-I/O over what Perceive already keeps (`decision_json`, the engine
//! snapshot). [`replay`] is the same rule as [`opensecond_perceive::decide_cascade`] with the two
//! cutoffs given directly; the parity test below pins it to the library's.

use opensecond_perceive::{
    CascadeAction, CascadeConfig, ConformalThresholds, GateRejectionReason, PerceptionDecision,
    PerceptionSnapshot,
};

/// The cascade's verdict on one reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Verdict {
    /// Kept as read: claims may change beliefs.
    Accept,
    /// Sent up to a stronger model.
    Escalate,
    /// Held back: nothing changes.
    Abstain,
}

impl Verdict {
    /// The wire name (`accept_local`, `escalate`, `abstain`), as Perceive keeps it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept_local",
            Self::Escalate => "escalate",
            Self::Abstain => "abstain",
        }
    }

    /// The verdict named `label` (as Perceive keeps it), if one.
    #[must_use]
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "accept_local" | "accept" => Some(Self::Accept),
            "escalate" => Some(Self::Escalate),
            "abstain" => Some(Self::Abstain),
            _ => None,
        }
    }

    const fn of(action: &CascadeAction) -> Self {
        match action {
            CascadeAction::AcceptLocal => Self::Accept,
            CascadeAction::Escalate { .. } => Self::Escalate,
            CascadeAction::Abstain { .. } => Self::Abstain,
        }
    }
}

/// The cutoffs the cascade applies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CascadeThresholds {
    /// Below it: abstain.
    pub tau_low: f64,
    /// At or above it (and past the other checks): accept.
    pub tau_high: f64,
    /// A mutating reading whose gate margin is below it is escalated.
    pub min_mutation_margin: f64,
    /// Held-out points the conformal cutoffs were fitted on (0: the cost-derived ones apply).
    pub calibration_n: usize,
}

impl CascadeThresholds {
    /// The cutoffs Perceive applies with `thresholds` and `config`: the stricter of the
    /// cost-derived (Bayes) and conformal ones once calibrated, else the Bayes ones.
    #[must_use]
    pub fn effective(thresholds: &ConformalThresholds, config: &CascadeConfig) -> Self {
        let (bayes_low, bayes_high) = config.costs.bayes_cutoffs();
        let conformal = config.use_conformal_thresholds && thresholds.calibration_n > 0;
        Self {
            tau_low: if conformal {
                bayes_low.min(thresholds.tau_low)
            } else {
                bayes_low
            },
            tau_high: if conformal {
                bayes_high.max(thresholds.tau_high)
            } else {
                bayes_high
            },
            min_mutation_margin: config.min_mutation_margin,
            calibration_n: thresholds.calibration_n,
        }
    }

    /// The cutoffs in effect for a kept engine snapshot, or Perceive's defaults without one
    /// (or one this version can't read).
    #[must_use]
    pub fn current(snapshot_json: Option<&str>) -> Self {
        snapshot_json
            .and_then(|json| serde_json::from_str::<PerceptionSnapshot>(json).ok())
            .map_or_else(
                || Self::effective(&ConformalThresholds::default(), &CascadeConfig::default()),
                |snapshot| Self::effective(&snapshot.thresholds, &snapshot.config.cascade),
            )
    }
}

/// The numbers behind one kept decision.
#[derive(Clone, Debug, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate fact the cascade or the Lab reads"
)]
pub struct DecisionMath {
    /// The verdict reached.
    pub verdict: Verdict,
    /// Its rationale, when it escalated or abstained.
    pub reason: Option<String>,
    /// The decision-token score before calibration.
    pub raw_confidence: f64,
    /// The calibrated confidence the cutoffs compare.
    pub calibrated_confidence: f64,
    /// Top-2 margin on `should_mutate_belief`.
    pub mutation_gate_margin: f64,
    /// Lowest probability among the decision fields.
    pub key_field_min_prob: f64,
    /// Whole-sequence confidence (inflated by forced syntax; diagnostic only).
    pub seq_conf: f64,
    /// Whether the reading would change beliefs.
    pub is_mutating: bool,
    /// Whether a claim's evidence span failed to verify.
    pub span_failure: bool,
    /// Whether forced syntax hid a low decision confidence.
    pub saturated: bool,
    /// Whether the model output parsed against the schema.
    pub schema_valid: bool,
    /// Inference latency, when measured.
    pub latency_ms: Option<f64>,
}

/// The math of a kept decision (`decision_json`), if this version can read it.
#[must_use]
pub fn decision_math(decision_json: &str) -> Option<DecisionMath> {
    let decision: PerceptionDecision = serde_json::from_str(decision_json).ok()?;
    let is_mutating = decision.candidate_lift.as_ref().is_some_and(|lift| {
        lift.track_a.should_mutate_belief && lift.track_a.dialogue_act.permits_mutation()
    });
    let span_failure = decision
        .gate_report
        .quarantined_claims
        .iter()
        .any(|q| matches!(q.reason, GateRejectionReason::UnverifiedEvidenceSpan { .. }));
    let reason = match &decision.cascade_action {
        CascadeAction::AcceptLocal => None,
        CascadeAction::Escalate { reason, .. } | CascadeAction::Abstain { reason, .. } => {
            Some(reason.clone())
        }
    };
    Some(DecisionMath {
        verdict: Verdict::of(&decision.cascade_action),
        reason,
        raw_confidence: decision.raw_confidence_score,
        calibrated_confidence: decision.calibrated_confidence,
        mutation_gate_margin: decision.margin_signal.mutation_gate_margin,
        key_field_min_prob: decision.margin_signal.key_field_min_prob,
        seq_conf: decision.margin_signal.seq_conf,
        is_mutating,
        span_failure,
        saturated: decision.saturation_report.is_saturated,
        schema_valid: decision.schema_valid,
        latency_ms: decision.latency_ms,
    })
}

/// The verdict the cascade reaches for `math` under `thresholds`: the same rule as
/// [`opensecond_perceive::decide_cascade`], with the cutoffs given directly.
#[must_use]
pub fn replay(math: &DecisionMath, thresholds: &CascadeThresholds) -> Verdict {
    let p = if math.calibrated_confidence.is_finite() {
        math.calibrated_confidence.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if math.span_failure {
        return if p < thresholds.tau_low {
            Verdict::Abstain
        } else {
            Verdict::Escalate
        };
    }
    if math.is_mutating && math.mutation_gate_margin < thresholds.min_mutation_margin {
        return Verdict::Escalate;
    }
    if p < thresholds.tau_low {
        Verdict::Abstain
    } else if p < thresholds.tau_high {
        Verdict::Escalate
    } else {
        Verdict::Accept
    }
}

#[cfg(test)]
mod tests {
    use opensecond_perceive::{TokenMarginSignal, decide_cascade};

    use super::*;

    fn math(p: f64, margin: f64, is_mutating: bool, span_failure: bool) -> DecisionMath {
        DecisionMath {
            verdict: Verdict::Accept,
            reason: None,
            raw_confidence: p,
            calibrated_confidence: p,
            mutation_gate_margin: margin,
            key_field_min_prob: p,
            seq_conf: 0.99,
            is_mutating,
            span_failure,
            saturated: false,
            schema_valid: true,
            latency_ms: None,
        }
    }

    #[test]
    fn replay_matches_bunyan_s_cascade_on_a_grid() {
        let calibrated = ConformalThresholds {
            tau_low: 0.33,
            tau_high: 0.89,
            calibration_n: 40,
            ..ConformalThresholds::default()
        };
        for thresholds in [ConformalThresholds::default(), calibrated] {
            let config = CascadeConfig::default();
            let effective = CascadeThresholds::effective(&thresholds, &config);
            for step in 0..=100_u32 {
                let p = f64::from(step) / 100.0;
                for margin in [0.0, 0.5, 0.75, 1.2, 3.0] {
                    for is_mutating in [false, true] {
                        for span_failure in [false, true] {
                            let signal =
                                TokenMarginSignal::from_decision_probs(p.max(0.01), p, p, margin);
                            let expected = Verdict::of(&decide_cascade(
                                p,
                                &signal,
                                is_mutating,
                                span_failure,
                                &thresholds,
                                &config,
                            ));
                            let got = replay(
                                &math(p, signal.mutation_gate_margin, is_mutating, span_failure),
                                &effective,
                            );
                            assert_eq!(
                                got, expected,
                                "p={p} margin={margin} mut={is_mutating} span={span_failure}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn defaults_are_the_cost_derived_cutoffs() {
        let current = CascadeThresholds::current(None);
        assert!((current.tau_low - 0.375).abs() < 1e-12);
        assert!((current.tau_high - 0.85).abs() < 1e-12);
        assert!((current.min_mutation_margin - 0.75).abs() < 1e-12);
        assert_eq!(CascadeThresholds::current(Some("not json")), current);
    }

    #[test]
    fn verdict_labels_round_trip() {
        for verdict in [Verdict::Accept, Verdict::Escalate, Verdict::Abstain] {
            assert_eq!(Verdict::from_label(verdict.as_str()), Some(verdict));
        }
        assert_eq!(Verdict::from_label("maybe"), None);
    }

    #[test]
    fn a_real_decision_replays_to_its_own_verdict_under_the_current_cutoffs() {
        use opensecond_perceive::{
            DeterministicStubModel, OpenProposal, PerceptionEngine, PerceptionEnvelope, ScopeId,
            SenderIdentity, Timestamp,
        };

        let scope = ScopeId::new("room:1");
        let mut engine = PerceptionEngine::new(scope.clone());
        let envelope = PerceptionEnvelope::new(
            "e-1",
            scope,
            "direct_message",
            SenderIdentity::new("u-1", "Owner"),
            Timestamp::from_ymd_hms(2026, 12, 10, 9, 0, 0),
            "sounds good",
        )
        .with_open_proposal(OpenProposal::new("p-1", "Ember", "Ship the build at 6?"));
        let decision = engine
            .perceive_with(&envelope, &[], &DeterministicStubModel::new(), None)
            .unwrap();
        let json = serde_json::to_string(&decision).unwrap();
        let math = decision_math(&json).unwrap();
        assert_eq!(math.verdict, Verdict::of(&decision.cascade_action));
        let current = CascadeThresholds::effective(engine.thresholds(), &CascadeConfig::default());
        assert_eq!(replay(&math, &current), math.verdict);
        // A cutoff above every confidence sends the same reading up instead.
        let strict = CascadeThresholds {
            tau_high: 1.0,
            ..current
        };
        assert_ne!(replay(&math, &strict), Verdict::Accept);
    }

    #[test]
    fn unreadable_decisions_have_no_math() {
        assert!(decision_math("{}").is_none());
    }
}
