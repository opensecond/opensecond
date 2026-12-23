//! Pure receipt decoders and offline replay math for Perceive, Focus, Compact, and Wake.
//!
//! Mirrors the sibling plugins' stored JSON shapes without importing sibling plugin crates.

use std::cmp::Ordering;

use opensecond_focus::{FocusSnapshot, RouterConfig};
use opensecond_perceive::{
    CascadeAction, CascadeConfig, ConformalThresholds, GateRejectionReason, PerceptionDecision,
    PerceptionSnapshot,
};
use serde::Deserialize;
use serde_json::Value;

// ── Perceive ────────────────────────────────────────────────────────────────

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
    /// The wire name (`accept_local`, `escalate`, `abstain`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept_local",
            Self::Escalate => "escalate",
            Self::Abstain => "abstain",
        }
    }

    /// Parses a persisted Perceive verdict label.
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

/// Cutoffs applied by the Perceive cascade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CascadeThresholds {
    /// Below it: abstain.
    pub tau_low: f64,
    /// At or above it (and past the other checks): accept.
    pub tau_high: f64,
    /// A mutating reading whose gate margin is below it is escalated.
    pub min_mutation_margin: f64,
    /// Held-out points used for conformal calibration (`0` uses Bayes cutoffs).
    pub calibration_n: usize,
}

impl CascadeThresholds {
    /// Effective cutoffs combining Bayes and calibrated conformal thresholds.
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

    /// Cutoffs in effect for a persisted engine snapshot, or defaults if absent/unreadable.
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

/// Numbers behind one stored Perceive decision.
#[derive(Clone, Debug, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate fact the cascade or the Lab reads"
)]
pub struct DecisionMath {
    /// Verdict reached.
    pub verdict: Verdict,
    /// Rationale when escalated or abstained.
    pub reason: Option<String>,
    /// Pre-calibration decision-token score.
    pub raw_confidence: f64,
    /// Calibrated confidence compared against cutoffs.
    pub calibrated_confidence: f64,
    /// Top-2 margin on `should_mutate_belief`.
    pub mutation_gate_margin: f64,
    /// Lowest probability among decision fields.
    pub key_field_min_prob: f64,
    /// Whole-sequence confidence (diagnostic only).
    pub seq_conf: f64,
    /// Whether the reading would mutate beliefs.
    pub is_mutating: bool,
    /// Whether a claim's evidence span failed verification.
    pub span_failure: bool,
    /// Whether forced syntax hid a low decision confidence.
    pub saturated: bool,
    /// Whether model output parsed against the schema.
    pub schema_valid: bool,
    /// Measured inference latency, if available.
    pub latency_ms: Option<f64>,
}

/// Decodes [`DecisionMath`] from a persisted `decision_json`.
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

/// Replays the Perceive cascade rule for `math` under candidate `thresholds`.
#[must_use]
pub fn replay_perceive(math: &DecisionMath, thresholds: &CascadeThresholds) -> Verdict {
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

// ── Focus ───────────────────────────────────────────────────────────────────

/// Router cutoffs read and replayed by the Lab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouterThresholds {
    /// Prior mass added to the top frame on the stack.
    pub stickiness_kappa: f64,
    /// Posterior needed to attach to a frame.
    pub attach_threshold: f64,
    /// Lead over runner-up needed to attach.
    pub min_margin: f64,
    /// New-topic posterior needed to open or reinforce a candidate.
    pub new_topic_threshold: f64,
}

impl RouterThresholds {
    /// Cutoffs matching `config`.
    #[must_use]
    pub const fn of(config: &RouterConfig) -> Self {
        Self {
            stickiness_kappa: config.stickiness_kappa,
            attach_threshold: config.attach_threshold,
            min_margin: config.min_margin,
            new_topic_threshold: config.new_topic_threshold,
        }
    }

    /// Cutoffs from a persisted engine snapshot, or router defaults if absent/unreadable.
    #[must_use]
    pub fn current(snapshot_json: Option<&str>) -> Self {
        snapshot_json
            .and_then(|json| serde_json::from_str::<FocusSnapshot>(json).ok())
            .map_or_else(
                || Self::of(&RouterConfig::default()),
                |snapshot| Self::of(&snapshot.config.router),
            )
    }
}

/// Outcome of a Focus routing decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Route {
    /// Attached to an existing frame.
    Attach,
    /// Opened or reinforced a candidate workstream.
    Candidate,
    /// Abstained from routing.
    Abstain,
}

impl Route {
    /// Wire name (`attach`, `create_candidate`, `abstain`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Attach => "attach",
            Self::Candidate => "create_candidate",
            Self::Abstain => "abstain",
        }
    }

    fn from_label(label: &str) -> Option<Self> {
        match label {
            "attach" => Some(Self::Attach),
            "create_candidate" | "candidate_promoted" => Some(Self::Candidate),
            "abstain" => Some(Self::Abstain),
            _ => None,
        }
    }
}

/// Shortlisted frame as recorded by the Focus gate.
#[derive(Clone, Debug, PartialEq)]
pub struct GateFrame {
    /// Frame identifier.
    pub frame_id: String,
    /// Sticky-CRP posterior.
    pub posterior: f64,
    /// Scorer affinity for the turn.
    pub affinity: f64,
}

/// Complete inputs to the Focus 3-way gate for one turn.
#[derive(Clone, Debug, PartialEq)]
pub struct GateInputs {
    /// Shortlisted frames as recorded.
    pub frames: Vec<GateFrame>,
    /// New-topic posterior.
    pub posterior_new: f64,
    /// Frame on top of the stack before routing.
    pub top_before: Option<String>,
    /// Top frame prior mass before stickiness.
    pub top_mass: f64,
    /// Stickiness `kappa` used at routing time.
    pub kappa: f64,
    /// Whether the turn could spawn a new topic.
    pub can_spawn: bool,
}

/// Numbers behind one stored Focus routing event.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteMath {
    /// Routing outcome.
    pub route: Route,
    /// Whether focus switched to another frame.
    pub switched: bool,
    /// Frame attached to, if any.
    pub frame_id: Option<String>,
    /// Attached frame posterior, if any.
    pub posterior: Option<f64>,
    /// New-topic posterior, when recorded.
    pub posterior_new: Option<f64>,
    /// Abstain rationale, when recorded.
    pub reason: Option<String>,
    /// Focus stack depth after the turn.
    pub stack_depth: Option<u64>,
    /// Extracted speech act.
    pub speech_act: Option<String>,
    /// Reading confidence.
    pub confidence: Option<f64>,
    /// Full gate inputs when recorded.
    pub gate: Option<GateInputs>,
}

/// Decodes [`RouteMath`] from a persisted Focus event payload JSON.
#[must_use]
pub fn route_math(payload_json: &str) -> Option<RouteMath> {
    let payload: Value = serde_json::from_str(payload_json).ok()?;
    let route = Route::from_label(payload.get("decision")?.as_str()?)?;
    let gate = payload.get("gate").and_then(read_gate);
    if route == Route::Abstain && gate.is_none() && payload.get("posteriorNew").is_none() {
        return None;
    }
    Some(RouteMath {
        route,
        switched: payload
            .get("switchedFocus")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        frame_id: str_of(&payload, "frameId"),
        posterior: payload.get("posterior").and_then(Value::as_f64),
        posterior_new: payload.get("posteriorNew").and_then(Value::as_f64),
        reason: str_of(&payload, "reason"),
        stack_depth: payload.get("stackDepth").and_then(Value::as_u64),
        speech_act: str_of(&payload, "speechAct"),
        confidence: payload.get("confidence").and_then(Value::as_f64),
        gate,
    })
}

fn str_of(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn read_gate(gate: &Value) -> Option<GateInputs> {
    let frames = gate
        .get("frames")?
        .as_array()?
        .iter()
        .map(|f| {
            Some(GateFrame {
                frame_id: f.get("frameId")?.as_str()?.to_owned(),
                posterior: f.get("posterior")?.as_f64()?,
                affinity: f.get("affinity")?.as_f64()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(GateInputs {
        frames,
        posterior_new: gate.get("posteriorNew")?.as_f64()?,
        top_before: str_of(gate, "topBefore"),
        top_mass: gate.get("topMass").and_then(Value::as_f64).unwrap_or(1.0),
        kappa: gate.get("kappa")?.as_f64()?,
        can_spawn: gate
            .get("canSpawn")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    })
}

/// Result of re-gating a Focus receipt under candidate thresholds.
#[derive(Clone, Debug, PartialEq)]
pub struct Regate {
    /// Replayed route.
    pub route: Route,
    /// Whether the replay switches focus.
    pub switched: bool,
    /// Deciding posterior under candidate thresholds.
    pub posterior: Option<f64>,
    /// Whether the replay used full gate inputs.
    pub exact: bool,
}

/// Re-gates `math` (originally routed under `current`) using `candidate` thresholds.
#[must_use]
pub fn regate(
    math: &RouteMath,
    current: &RouterThresholds,
    candidate: &RouterThresholds,
) -> Regate {
    match &math.gate {
        Some(gate) => regate_exact(gate, candidate),
        None => regate_coarse(math, current, candidate),
    }
}

fn regate_exact(gate: &GateInputs, candidate: &RouterThresholds) -> Regate {
    let scale = |id: &str| {
        if gate.top_before.as_deref() == Some(id) {
            let old = (gate.top_mass + gate.kappa).max(1e-6);
            (gate.top_mass + candidate.stickiness_kappa).max(1e-6) / old
        } else {
            1.0
        }
    };
    let mut ranked: Vec<(String, f64, f64)> = gate
        .frames
        .iter()
        .map(|f| {
            (
                f.frame_id.clone(),
                f.posterior * scale(&f.frame_id),
                f.affinity,
            )
        })
        .collect();
    let total = (ranked.iter().map(|r| r.1).sum::<f64>() + gate.posterior_new).max(1e-12);
    for r in &mut ranked {
        r.1 = (r.1 / total).clamp(0.0, 1.0);
    }
    let posterior_new = (gate.posterior_new / total).clamp(0.0, 1.0);
    ranked.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });

    let tie = ranked.len() >= 2
        && ranked[0].2 >= 0.48
        && ranked[1].2 >= 0.48
        && (ranked[0].2 - ranked[1].2).abs() <= 0.06;
    if !tie && let Some((best, best_p, _)) = ranked.first() {
        let second = ranked.get(1).map_or(0.0, |r| r.1);
        if *best_p >= candidate.attach_threshold
            && (best_p - second >= candidate.min_margin || ranked.len() == 1)
            && *best_p >= posterior_new
        {
            return Regate {
                route: Route::Attach,
                switched: gate.top_before.as_deref() != Some(best.as_str()),
                posterior: Some(*best_p),
                exact: true,
            };
        }
    }
    let best_p = ranked.first().map_or(0.0, |r| r.1);
    let route = if posterior_new >= candidate.new_topic_threshold
        && posterior_new > best_p
        && gate.can_spawn
    {
        Route::Candidate
    } else {
        Route::Abstain
    };
    Regate {
        route,
        switched: false,
        posterior: Some(if route == Route::Candidate {
            posterior_new
        } else {
            best_p
        }),
        exact: true,
    }
}

fn regate_coarse(
    math: &RouteMath,
    current: &RouterThresholds,
    candidate: &RouterThresholds,
) -> Regate {
    match math.route {
        Route::Attach => {
            let p = math.posterior.unwrap_or(1.0);
            let p = if math.switched {
                p
            } else {
                let odds = p / (1.0 - p).max(1e-9);
                let odds =
                    odds * (1.0 + candidate.stickiness_kappa) / (1.0 + current.stickiness_kappa);
                odds / (1.0 + odds)
            };
            let keeps = p >= candidate.attach_threshold;
            Regate {
                route: if keeps { Route::Attach } else { Route::Abstain },
                switched: keeps && math.switched,
                posterior: Some(p),
                exact: false,
            }
        }
        Route::Candidate => {
            let p = math.posterior_new.unwrap_or(1.0);
            Regate {
                route: if p >= candidate.new_topic_threshold {
                    Route::Candidate
                } else {
                    Route::Abstain
                },
                switched: false,
                posterior: Some(p),
                exact: false,
            }
        }
        Route::Abstain => Regate {
            route: Route::Abstain,
            switched: false,
            posterior: math.posterior_new,
            exact: false,
        },
    }
}

// ── Compact ─────────────────────────────────────────────────────────────────

/// One named number inside a stored Compact receipt.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactReceiptNumber {
    /// Key name.
    pub key: String,
    /// Numeric value.
    pub value: f64,
    /// Threshold compared against, if any.
    #[serde(default)]
    pub threshold: Option<f64>,
}

/// One named fact inside a stored Compact receipt.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactReceiptFact {
    /// Key name.
    pub key: String,
    /// Fact value.
    pub value: String,
}

/// Decoded Compact receipt stored in `plugin_compact_turns.receipt_json`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactReceipt {
    /// `fire` or `hold`.
    pub decision: String,
    /// Whether the plugin acted on the decision.
    pub acted: bool,
    /// One-line summary.
    pub summary: String,
    /// Whether the receipt represents an anomaly.
    pub anomaly: bool,
    /// Associated numeric measurements.
    pub numbers: Vec<CompactReceiptNumber>,
    /// Associated string facts.
    pub facts: Vec<CompactReceiptFact>,
}

/// Decodes a stored Compact receipt JSON string.
#[must_use]
pub fn compact_receipt_of(raw_json: &str) -> Option<CompactReceipt> {
    serde_json::from_str(raw_json).ok()
}

// ── Wake ────────────────────────────────────────────────────────────────────

/// Subset of a stored Wake event math record read by the Lab.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WakeEventMath {
    /// Event identifier.
    pub event_id: i64,
    /// Event kind.
    pub kind: String,
    /// Calibrated action rate.
    pub p: f64,
    /// Decision rationale.
    pub reason: String,
}

/// Subset of a stored Wake gate receipt read by the Lab.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WakeGateReceipt {
    /// Reason Active mode overrode the verdict, if any.
    #[serde(default)]
    pub override_reason: Option<String>,
    /// Per-event math entries.
    #[serde(default)]
    pub events: Vec<WakeEventMath>,
}

/// Decodes a stored Wake receipt detail JSON string.
#[must_use]
pub fn wake_receipt_of(detail_json: &str) -> Option<WakeGateReceipt> {
    serde_json::from_str(detail_json).ok()
}

/// Whether a Wake verdict wire name spends a turn (`wake` or `ask`).
#[must_use]
pub fn would_wake(verdict: &str) -> bool {
    verdict == "wake" || verdict == "ask"
}

/// Whether a Wake verdict disagrees with the observed turn outcome.
#[must_use]
pub fn disagrees(verdict: &str, outcome: Option<&str>) -> Option<bool> {
    let acted = match outcome? {
        "replied" | "worked" => true,
        "no_reply" => false,
        _ => return None,
    };
    Some(would_wake(verdict) != acted)
}

#[cfg(test)]
mod tests {
    use opensecond_perceive::{TokenMarginSignal, decide_cascade};
    use serde_json::json;

    use super::*;

    fn perceive_math(p: f64, margin: f64, is_mutating: bool, span_failure: bool) -> DecisionMath {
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
    fn replay_matches_perceive_cascade_on_a_grid() {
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
                            let got = replay_perceive(
                                &perceive_math(
                                    p,
                                    signal.mutation_gate_margin,
                                    is_mutating,
                                    span_failure,
                                ),
                                &effective,
                            );
                            assert_eq!(got, expected);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn focus_gate_replay_and_wake_compact_decoders() {
        let payload = json!({
            "decision": "abstain",
            "posteriorNew": 0.3,
            "gate": {
                "frames": [{"frameId": "a", "posterior": 0.4, "affinity": 0.5}],
                "posteriorNew": 0.3,
                "topBefore": "a",
                "topMass": 1.7,
                "kappa": 2.5,
                "canSpawn": false
            }
        });
        let math = route_math(&payload.to_string()).unwrap();
        let replayed = regate(
            &math,
            &RouterThresholds::current(None),
            &RouterThresholds::current(None),
        );
        assert!(replayed.exact);
        assert_eq!(replayed.route, Route::Abstain);

        assert_eq!(disagrees("drop", Some("replied")), Some(true));
        assert_eq!(disagrees("drop", Some("no_reply")), Some(false));
        assert_eq!(disagrees("wake", Some("cut")), None);
        assert!(compact_receipt_of("{").is_none());
        assert!(wake_receipt_of("{").is_none());
        assert!(decision_math("{}").is_none());
    }
}
