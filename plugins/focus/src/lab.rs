//! The Lab's view of Focus (developer mode): the numbers behind each routing receipt, the
//! router thresholds in effect, and a pure re-gating of kept receipts under other thresholds.
//!
//! Every routing event Focus keeps carries a `gate` object: the shortlisted
//! frames' Sticky-CRP posteriors and affinities, the new-topic posterior, the frame on top of
//! the stack before the turn with its prior mass, and the stickiness `kappa` used. That is
//! everything `opensecond_focus`'s 3-way gate reads, so [`regate`] replays such a receipt exactly:
//! a new `kappa` rescales the top frame's prior (`mass + kappa`) and the posteriors are
//! renormalized; the attach, new-topic and abstain rules are the router's own. Receipts kept
//! before the gate object existed are re-gated coarsely (their one posterior against the new
//! cutoffs, `kappa` as a unit-mass odds change on a stay) and say so.

use std::cmp::Ordering;

use opensecond_focus::{FocusEngine, FocusSnapshot, RouteReceipt, RouterConfig};
use serde_json::{Value, json};

/// The router cutoffs the Lab reads and replays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouterThresholds {
    /// Prior mass added to the frame on top of the stack.
    pub stickiness_kappa: f64,
    /// Posterior a frame needs to take a turn.
    pub attach_threshold: f64,
    /// Lead over the runner-up a frame needs to take a turn.
    pub min_margin: f64,
    /// New-topic posterior needed to open (or reinforce) a candidate.
    pub new_topic_threshold: f64,
}

impl RouterThresholds {
    /// The cutoffs of `config`.
    #[must_use]
    pub const fn of(config: &RouterConfig) -> Self {
        Self {
            stickiness_kappa: config.stickiness_kappa,
            attach_threshold: config.attach_threshold,
            min_margin: config.min_margin,
            new_topic_threshold: config.new_topic_threshold,
        }
    }

    /// The cutoffs a kept engine snapshot routes with, or the router's defaults without one.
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

/// What a routing did with a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Route {
    /// The turn joined an existing frame.
    Attach,
    /// The turn opened or reinforced a candidate workstream.
    Candidate,
    /// The router held back.
    Abstain,
}

impl Route {
    /// The wire name (`attach`, `create_candidate`, `abstain`).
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

/// One shortlisted frame as the gate saw it.
#[derive(Clone, Debug, PartialEq)]
pub struct GateFrame {
    /// The frame.
    pub frame_id: String,
    /// Its Sticky-CRP posterior.
    pub posterior: f64,
    /// The scorer's affinity for the turn.
    pub affinity: f64,
}

/// Everything the 3-way gate read for one turn.
#[derive(Clone, Debug, PartialEq)]
pub struct GateInputs {
    /// The shortlisted frames, as kept.
    pub frames: Vec<GateFrame>,
    /// The new-topic posterior.
    pub posterior_new: f64,
    /// The frame on top of the stack before the turn.
    pub top_before: Option<String>,
    /// That frame's prior mass before stickiness (`1 + ln(1 + recent turns)`).
    pub top_mass: f64,
    /// The stickiness `kappa` the turn was routed with.
    pub kappa: f64,
    /// Whether the turn had enough signal to open a new topic.
    pub can_spawn: bool,
}

/// The numbers behind one kept routing receipt.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteMath {
    /// What the router did.
    pub route: Route,
    /// Whether the turn moved the focus to another frame.
    pub switched: bool,
    /// The frame it joined, if it attached.
    pub frame_id: Option<String>,
    /// The joined frame's posterior, if it attached.
    pub posterior: Option<f64>,
    /// The new-topic posterior, when kept.
    pub posterior_new: Option<f64>,
    /// The router's reason, when it held back.
    pub reason: Option<String>,
    /// The focus stack's depth after the turn.
    pub stack_depth: Option<u64>,
    /// The reading's speech act.
    pub speech_act: Option<String>,
    /// The reading's confidence.
    pub confidence: Option<f64>,
    /// The gate's whole input, on receipts kept with it.
    pub gate: Option<GateInputs>,
}

/// The routing math of a kept Focus event, if it is a routing (`attach`, `create_candidate`,
/// `candidate_promoted` or a router `abstain` with posteriors).
#[must_use]
pub fn route_math(payload_json: &str) -> Option<RouteMath> {
    let payload: Value = serde_json::from_str(payload_json).ok()?;
    let route = Route::from_label(payload.get("decision")?.as_str()?)?;
    let gate = payload.get("gate").and_then(read_gate);
    // A reading the extractor abstained on (no posteriors at all) is not a routing.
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

/// What the gate reads about the stack before a turn is routed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GateContext {
    top_before: Option<String>,
    top_mass: f64,
    kappa: f64,
    no_active_frames: bool,
}

impl GateContext {
    /// The stack of `engine` as it stands before the turn.
    pub(crate) fn before(engine: &FocusEngine) -> Self {
        let top = engine.focus_stack().last();
        let top_mass = top.and_then(|id| engine.frame(id)).map_or(1.0, |frame| {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a frame keeps at most a few dozen recent turns"
            )]
            let turns = frame.recent_turns.len() as f64;
            1.0 + (1.0 + turns).ln()
        });
        Self {
            top_before: top.map(|id| id.as_str().to_owned()),
            top_mass,
            kappa: engine.config().router.stickiness_kappa,
            no_active_frames: engine.frames().next().is_none(),
        }
    }

    /// The `gate` object kept with the routing `receipt`.
    pub(crate) fn inputs(&self, receipt: &RouteReceipt) -> Value {
        let affinity = |id: &str| {
            receipt
                .scores
                .iter()
                .find(|s| s.frame_id.as_str() == id)
                .map_or(0.0, |s| s.affinity)
        };
        let frames: Vec<Value> = receipt
            .frame_posteriors
            .iter()
            .map(|(id, posterior)| {
                json!({
                    "frameId": id.as_str(),
                    "posterior": posterior,
                    "affinity": affinity(id.as_str()),
                })
            })
            .collect();
        json!({
            "frames": frames,
            "posteriorNew": receipt.posterior_new,
            "topBefore": self.top_before,
            "topMass": self.top_mass,
            "kappa": self.kappa,
            "canSpawn": receipt.signal.content_token_count >= 2
                || receipt.signal.explicit_switch_cue
                || self.no_active_frames,
        })
    }
}

/// What a receipt comes to under other thresholds.
#[derive(Clone, Debug, PartialEq)]
pub struct Regate {
    /// The route it would take.
    pub route: Route,
    /// Whether that moves the focus to another frame.
    pub switched: bool,
    /// The deciding posterior under the new thresholds.
    pub posterior: Option<f64>,
    /// Whether the replay is exact (the receipt kept the gate's whole input).
    pub exact: bool,
}

/// Re-gates `math` (routed under `current`) with `candidate`'s thresholds.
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
    // Rescale the top frame's prior from (mass + kappa) to (mass + kappa'), then renormalize.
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
            // A stay on the top frame: its odds move by (1 + kappa') / (1 + kappa).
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

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> RouterThresholds {
        RouterThresholds::current(None)
    }

    fn gate(frames: &[(&str, f64, f64)], posterior_new: f64, top: Option<&str>) -> GateInputs {
        GateInputs {
            frames: frames
                .iter()
                .map(|(id, p, a)| GateFrame {
                    frame_id: (*id).to_owned(),
                    posterior: *p,
                    affinity: *a,
                })
                .collect(),
            posterior_new,
            top_before: top.map(str::to_owned),
            top_mass: 1.0,
            kappa: defaults().stickiness_kappa,
            can_spawn: true,
        }
    }

    fn math_with(gate: GateInputs) -> RouteMath {
        RouteMath {
            route: Route::Attach,
            switched: false,
            frame_id: None,
            posterior: None,
            posterior_new: Some(gate.posterior_new),
            reason: None,
            stack_depth: None,
            speech_act: None,
            confidence: None,
            gate: Some(gate),
        }
    }

    #[test]
    fn defaults_are_the_router_s() {
        let d = defaults();
        let r = RouterConfig::default();
        assert!((d.stickiness_kappa - r.stickiness_kappa).abs() < f64::EPSILON);
        assert!((d.attach_threshold - r.attach_threshold).abs() < f64::EPSILON);
        assert!((d.min_margin - r.min_margin).abs() < f64::EPSILON);
    }

    #[test]
    fn the_same_thresholds_replay_the_same_route() {
        let math = math_with(gate(&[("a", 0.7, 0.6), ("b", 0.1, 0.2)], 0.2, Some("a")));
        let again = regate(&math, &defaults(), &defaults());
        assert_eq!(again.route, Route::Attach);
        assert!(!again.switched);
        assert!((again.posterior.unwrap() - 0.7).abs() < 1e-9);
        assert!(again.exact);
    }

    #[test]
    fn less_stickiness_lets_a_rival_take_the_turn_or_hold_back() {
        // The top frame wins only through its stickiness.
        let math = math_with(gate(
            &[("top", 0.62, 0.3), ("rival", 0.3, 0.5)],
            0.08,
            Some("top"),
        ));
        let loose = RouterThresholds {
            stickiness_kappa: 0.0,
            ..defaults()
        };
        let replayed = regate(&math, &defaults(), &loose);
        assert_ne!(replayed.route, Route::Attach);
        assert!(replayed.posterior.unwrap() < 0.62);
    }

    #[test]
    fn a_lower_attach_cutoff_turns_an_abstain_into_a_switch() {
        let math = math_with(gate(&[("a", 0.2, 0.3), ("b", 0.5, 0.4)], 0.3, Some("a")));
        assert_eq!(
            regate(&math, &defaults(), &defaults()).route,
            Route::Abstain
        );
        let eager = RouterThresholds {
            attach_threshold: 0.45,
            ..defaults()
        };
        let replayed = regate(&math, &defaults(), &eager);
        assert_eq!(replayed.route, Route::Attach);
        assert!(replayed.switched);
    }

    #[test]
    fn a_tie_between_two_close_frames_never_attaches() {
        let math = math_with(gate(&[("a", 0.8, 0.6), ("b", 0.1, 0.58)], 0.1, None));
        assert_ne!(regate(&math, &defaults(), &defaults()).route, Route::Attach);
    }

    #[test]
    fn old_receipts_replay_coarsely() {
        let math =
            route_math(r#"{"decision":"attach","posterior":0.6,"switchedFocus":true}"#).unwrap();
        assert!(math.gate.is_none());
        let strict = RouterThresholds {
            attach_threshold: 0.7,
            ..defaults()
        };
        let replayed = regate(&math, &defaults(), &strict);
        assert_eq!(replayed.route, Route::Abstain);
        assert!(!replayed.exact);
        assert_eq!(regate(&math, &defaults(), &defaults()).route, Route::Attach);
    }

    #[test]
    fn reads_a_kept_gate_and_skips_non_routings() {
        let payload = json!({
            "decision": "abstain",
            "posteriorNew": 0.3,
            "reason": "competing frame posteriors within ambiguity margin",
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
        let gate = math.gate.unwrap();
        assert_eq!(gate.frames.len(), 1);
        assert!(!gate.can_spawn);
        assert!(route_math(r#"{"decision":"abstain","reason":"no extractor"}"#).is_none());
        assert!(route_math(r#"{"reason":"task synced"}"#).is_none());
    }
}
