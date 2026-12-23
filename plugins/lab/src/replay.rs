//! The offline what-if: the window's Perceive decisions and Focus routings decided again
//! under candidate thresholds, in memory, with the deltas side by side. Nothing live changes:
//! the receipts are read, re-decided and dropped.

use std::time::Instant;

use opensecond_api::lab::{
    LabDecisionCounts, LabFlip, LabReplay, LabReplayRequest, LabStage, LabVerdict,
};

use crate::math::{
    CascadeThresholds, DecisionMath, Route, RouterThresholds, Verdict, regate, replay_perceive,
};
use crate::service::{Collected, LabError, Window, thresholds_of};

/// The most flips listed.
const MAX_FLIPS: usize = 100;

fn invalid(message: &str) -> LabError {
    LabError::Invalid(message.to_owned())
}

/// The candidates: `request`'s values over the current ones, checked.
fn candidates(
    request: &LabReplayRequest,
    cascade: &CascadeThresholds,
    router: &RouterThresholds,
) -> Result<(CascadeThresholds, RouterThresholds), LabError> {
    let unit = |value: Option<f64>, current: f64, name: &str| -> Result<f64, LabError> {
        match value {
            None => Ok(current),
            Some(v) if v.is_finite() && (0.0..=1.0).contains(&v) => Ok(v),
            Some(_) => Err(LabError::Invalid(format!("{name} must be between 0 and 1"))),
        }
    };
    let cascade = CascadeThresholds {
        tau_low: unit(request.tau_low, cascade.tau_low, "tauLow")?,
        tau_high: unit(request.tau_high, cascade.tau_high, "tauHigh")?,
        min_mutation_margin: match request.min_mutation_margin {
            None => cascade.min_mutation_margin,
            Some(v) if v.is_finite() && (0.0..=10.0).contains(&v) => v,
            Some(_) => return Err(invalid("minMutationMargin must be between 0 and 10")),
        },
        calibration_n: cascade.calibration_n,
    };
    if cascade.tau_low >= cascade.tau_high {
        return Err(invalid("tauLow must be below tauHigh"));
    }
    let router = RouterThresholds {
        stickiness_kappa: match request.stickiness_kappa {
            None => router.stickiness_kappa,
            Some(v) if v.is_finite() && (0.0..=50.0).contains(&v) => v,
            Some(_) => return Err(invalid("stickinessKappa must be between 0 and 50")),
        },
        attach_threshold: unit(
            request.attach_threshold,
            router.attach_threshold,
            "attachThreshold",
        )?,
        min_margin: unit(request.min_margin, router.min_margin, "minMargin")?,
        new_topic_threshold: unit(
            request.new_topic_threshold,
            router.new_topic_threshold,
            "newTopicThreshold",
        )?,
    };
    Ok((cascade, router))
}

fn count_perceive(counts: &mut LabDecisionCounts, verdict: Verdict) {
    match verdict {
        Verdict::Accept => counts.accept += 1,
        Verdict::Escalate => counts.escalate += 1,
        Verdict::Abstain => counts.abstain += 1,
    }
}

fn count_focus(counts: &mut LabDecisionCounts, route: Route, switched: bool) {
    match route {
        Route::Attach => {
            counts.attach += 1;
            counts.switches += u64::from(switched);
        }
        Route::Candidate => counts.candidates += 1,
        Route::Abstain => counts.focus_abstain += 1,
    }
}

/// A decision this version can't read in full: its kept verdict and confidence alone.
fn coarse(verdict: Verdict, confidence: f64) -> DecisionMath {
    DecisionMath {
        verdict,
        reason: None,
        raw_confidence: confidence,
        calibrated_confidence: confidence,
        mutation_gate_margin: f64::INFINITY,
        key_field_min_prob: confidence,
        seq_conf: confidence,
        is_mutating: false,
        span_failure: false,
        saturated: false,
        schema_valid: false,
        latency_ms: None,
    }
}

/// Precision tallies: (acted and labeled, of which should have).
#[derive(Default)]
struct Tally {
    acted: usize,
    good: usize,
}

impl Tally {
    fn add(&mut self, acted: bool, should: Option<bool>) {
        if let Some(should) = should
            && acted
        {
            self.acted += 1;
            self.good += usize::from(should);
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "counts of receipts are far below 2^52"
    )]
    fn precision(&self) -> Option<f64> {
        (self.acted > 0).then(|| self.good as f64 / self.acted as f64)
    }
}

/// One replay's running counts.
#[derive(Default)]
struct Run {
    before: LabDecisionCounts,
    after: LabDecisionCounts,
    flips: Vec<LabFlip>,
    replayed: u64,
    exact: u64,
    labeled: u64,
    was: Tally,
    would: Tally,
}

impl Run {
    /// Scores one receipt's label against what was and what would be done.
    fn judge(&mut self, verdict: Option<LabVerdict>, old_acted: bool, new_acted: bool) {
        let should = verdict.map(|v| v.should_act(old_acted));
        self.labeled += u64::from(should.is_some());
        self.was.add(old_acted, should);
        self.would.add(new_acted, should);
    }

    fn perceive(&mut self, collected: &Collected, cascade: &CascadeThresholds) {
        for (row, math) in &collected.perceive {
            let Some(old) = Verdict::from_label(&row.cascade_action) else {
                continue;
            };
            let id = format!("perceive:{}", row.decision_id);
            let math = math.clone().map_or_else(
                || coarse(old, row.calibrated_confidence),
                |m| {
                    self.exact += 1;
                    m
                },
            );
            let new = replay_perceive(&math, cascade);
            self.replayed += 1;
            count_perceive(&mut self.before, old);
            count_perceive(&mut self.after, new);
            let verdict = collected.verdict_of(&id);
            self.judge(verdict, old == Verdict::Accept, new == Verdict::Accept);
            if new != old {
                self.flips.push(LabFlip {
                    receipt_id: id,
                    stage: LabStage::Perceive,
                    before: old.as_str().to_owned(),
                    after: new.as_str().to_owned(),
                    value: Some(math.calibrated_confidence),
                    verdict,
                });
            }
        }
    }

    fn focus(
        &mut self,
        collected: &Collected,
        current: &RouterThresholds,
        router: &RouterThresholds,
    ) {
        let name = |route: Route, switched: bool| {
            if route == Route::Attach && switched {
                "attach (switch)".to_owned()
            } else {
                route.as_str().to_owned()
            }
        };
        for (row, math) in &collected.focus {
            let Some(math) = math else {
                continue;
            };
            let id = format!("focus:{}", row.id);
            let new = regate(math, current, router);
            self.replayed += 1;
            self.exact += u64::from(new.exact);
            count_focus(&mut self.before, math.route, math.switched);
            count_focus(&mut self.after, new.route, new.switched);
            let verdict = collected.verdict_of(&id);
            self.judge(
                verdict,
                math.route != Route::Abstain,
                new.route != Route::Abstain,
            );
            if new.route != math.route || new.switched != math.switched {
                self.flips.push(LabFlip {
                    receipt_id: id,
                    stage: LabStage::Focus,
                    before: name(math.route, math.switched),
                    after: name(new.route, new.switched),
                    value: new.posterior,
                    verdict,
                });
            }
        }
    }
}

pub(crate) fn replay(
    window: Window,
    collected: &Collected,
    request: &LabReplayRequest,
) -> Result<LabReplay, LabError> {
    let started = Instant::now();
    let current_router = collected.router();
    let (cascade, router) = candidates(request, &collected.cascade(), &current_router)?;
    let mut run = Run::default();
    run.perceive(collected, &cascade);
    run.focus(collected, &current_router, &router);

    let changed = u64::try_from(run.flips.len()).unwrap_or(u64::MAX);
    run.flips.sort_by(|a, b| {
        b.verdict
            .is_some()
            .cmp(&a.verdict.is_some())
            .then_with(|| a.receipt_id.cmp(&b.receipt_id))
    });
    run.flips.truncate(MAX_FLIPS);
    Ok(LabReplay {
        days: window.days,
        since: window.since_secs(),
        elapsed_micros: u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
        current: collected.thresholds(),
        candidate: thresholds_of(&cascade, &router),
        replayed: run.replayed,
        exact: run.exact,
        before: run.before,
        after: run.after,
        changed,
        flips: run.flips,
        precision_before: run.was.precision(),
        precision_after: run.would.precision(),
        labeled: run.labeled,
    })
}

#[cfg(test)]
mod tests {
    use crate::host::{FocusEventRow, PerceiveDecisionRow};
    use crate::math::route_math;

    use super::*;

    fn row(id: &str, action: &str, confidence: f64) -> (PerceiveDecisionRow, Option<DecisionMath>) {
        (
            PerceiveDecisionRow {
                decision_id: id.to_owned(),
                room_id: Some(1),
                message_id: None,
                social_tone: "neutral".to_owned(),
                dialogue_act: None,
                modality: None,
                cascade_action: action.to_owned(),
                calibrated_confidence: confidence,
                mutated_claims: 0,
                quarantined_claims: 0,
                requires_escalation: false,
                saturated: false,
                decision_json: "{}".to_owned(),
                created_at_secs: 0,
            },
            None,
        )
    }

    fn collected() -> Collected {
        Collected {
            perceive: vec![
                row("a", "accept_local", 0.9),
                row("b", "escalate", 0.6),
                row("c", "abstain", 0.2),
            ],
            ..Collected::default()
        }
    }

    fn window() -> Window {
        Window::last(Some(7), "2026-12-10T00:00:00Z".parse().unwrap())
    }

    #[test]
    fn the_current_thresholds_change_nothing() {
        let replay = replay(window(), &collected(), &LabReplayRequest::default()).unwrap();
        assert_eq!(replay.before, replay.after);
        assert_eq!(replay.changed, 0);
        assert_eq!(replay.replayed, 3);
        assert_eq!(replay.exact, 0);
    }

    #[test]
    fn a_lower_accept_cutoff_accepts_the_escalation_and_is_deterministic() {
        let request = LabReplayRequest {
            tau_high: Some(0.55),
            ..LabReplayRequest::default()
        };
        let first = replay(window(), &collected(), &request).unwrap();
        assert_eq!(first.before.accept, 1);
        assert_eq!(first.after.accept, 2);
        assert_eq!(first.after.escalate, 0);
        assert_eq!(first.changed, 1);
        assert_eq!(first.flips[0].receipt_id, "perceive:b");
        assert_eq!(first.flips[0].after, "accept_local");
        let second = replay(window(), &collected(), &request).unwrap();
        assert_eq!(
            (first.after, first.flips.clone()),
            (second.after, second.flips.clone())
        );
    }

    #[test]
    fn a_large_window_replays_in_well_under_a_second() {
        let gate = serde_json::json!({
            "decision": "attach",
            "posterior": 0.61,
            "switchedFocus": true,
            "gate": {
                "frames": [
                    {"frameId": "a", "posterior": 0.2, "affinity": 0.3},
                    {"frameId": "b", "posterior": 0.61, "affinity": 0.45}
                ],
                "posteriorNew": 0.19, "topBefore": "a", "topMass": 1.0, "kappa": 2.5,
                "canSpawn": true
            }
        })
        .to_string();
        let math = route_math(&gate);
        let mut big = Collected::default();
        for i in 0..20_000_u32 {
            let p = f64::from(i % 100) / 100.0;
            let action = if p >= 0.85 {
                "accept_local"
            } else if p >= 0.375 {
                "escalate"
            } else {
                "abstain"
            };
            big.perceive.push(row(&format!("d-{i}"), action, p));
        }
        for i in 0..20_000_i64 {
            big.focus.push((
                FocusEventRow {
                    id: i,
                    scope_id: "room:1".to_owned(),
                    kind: "stack_updated".to_owned(),
                    summary: String::new(),
                    payload_json: gate.clone(),
                    created_at_secs: 0,
                },
                math.clone(),
            ));
        }
        let request = LabReplayRequest {
            tau_high: Some(0.7),
            stickiness_kappa: Some(0.5),
            ..LabReplayRequest::default()
        };
        let replay = replay(window(), &big, &request).unwrap();
        assert_eq!(replay.replayed, 40_000);
        assert!(replay.flips.len() <= MAX_FLIPS);
        assert!(
            replay.elapsed_micros < 1_000_000,
            "took {} us",
            replay.elapsed_micros
        );
    }

    #[test]
    fn thresholds_out_of_range_are_refused() {
        for request in [
            LabReplayRequest {
                tau_low: Some(0.9),
                tau_high: Some(0.5),
                ..LabReplayRequest::default()
            },
            LabReplayRequest {
                attach_threshold: Some(1.5),
                ..LabReplayRequest::default()
            },
            LabReplayRequest {
                stickiness_kappa: Some(f64::NAN),
                ..LabReplayRequest::default()
            },
        ] {
            assert!(matches!(
                replay(window(), &collected(), &request),
                Err(LabError::Invalid(_))
            ));
        }
    }
}
