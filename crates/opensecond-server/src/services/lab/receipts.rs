//! Each kept record as one Lab receipt: what the gate decided, whether it acted, and the
//! numbers and facts behind it.

use opensecond_api::lab::{LabFact, LabNumber, LabReceipt, LabStage};
use opensecond_db::{
    BeliefsReceiptRow, CompactTurnRow, FocusEventRow, PerceiveDecisionRow, WakeReceiptRow,
};
use opensecond_plugin_compact::lab::receipt_of as compact_receipt_of;
use opensecond_plugin_focus::lab::{Route, RouteMath, RouterThresholds};
use opensecond_plugin_perceive::lab::{CascadeThresholds, DecisionMath, Verdict};

/// A receipt as the Lab reads it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Receipt {
    pub(crate) view: LabReceipt,
}

impl Receipt {
    /// Whether `needle` (lower case) is in its id, decision, summary or facts.
    pub(crate) fn matches(&self, needle: &str) -> bool {
        let has = |s: &str| s.to_lowercase().contains(needle);
        has(&self.view.id)
            || has(&self.view.decision)
            || has(&self.view.summary)
            || self.view.facts.iter().any(|f| has(&f.value) || has(&f.key))
    }
}

fn number(key: &str, value: f64, threshold: Option<f64>) -> LabNumber {
    LabNumber {
        key: key.to_owned(),
        value,
        threshold,
    }
}

fn fact(key: &str, value: impl Into<String>) -> LabFact {
    LabFact {
        key: key.to_owned(),
        value: value.into(),
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "claim, stack, event and tool counts are small"
)]
fn count(n: i64) -> f64 {
    n as f64
}

/// A Perceive decision. `math` is none for a decision this version can't read; its kept
/// columns still say what was decided.
pub(crate) fn perceive(
    row: &PerceiveDecisionRow,
    math: Option<&DecisionMath>,
    cascade: &CascadeThresholds,
) -> Receipt {
    let verdict = Verdict::from_label(&row.cascade_action);
    let mut numbers = vec![
        number(
            "calibrated_confidence",
            row.calibrated_confidence,
            Some(cascade.tau_high),
        ),
        number("tau_low", cascade.tau_low, None),
        number("tau_high", cascade.tau_high, None),
    ];
    let mut facts = Vec::new();
    if let Some(act) = &row.dialogue_act {
        facts.push(fact("dialogue_act", act.clone()));
    }
    if let Some(modality) = &row.modality {
        facts.push(fact("modality", modality.clone()));
    }
    facts.push(fact("tone", row.social_tone.clone()));
    let mut span_failure = false;
    if let Some(math) = math {
        numbers.push(number("raw_confidence", math.raw_confidence, None));
        numbers.push(number(
            "mutation_gate_margin",
            math.mutation_gate_margin,
            math.is_mutating.then_some(cascade.min_mutation_margin),
        ));
        numbers.push(number("key_field_min_prob", math.key_field_min_prob, None));
        numbers.push(number("seq_conf", math.seq_conf, None));
        if let Some(latency) = math.latency_ms {
            numbers.push(number("latency_ms", latency, None));
        }
        if let Some(reason) = &math.reason {
            facts.push(fact("reason", reason.clone()));
        }
        if math.is_mutating {
            facts.push(fact("mutating", "yes"));
        }
        if math.span_failure {
            facts.push(fact("span", "unverified evidence span"));
        }
        span_failure = math.span_failure;
    }
    numbers.push(number("mutated_claims", count(row.mutated_claims), None));
    numbers.push(number(
        "quarantined_claims",
        count(row.quarantined_claims),
        None,
    ));
    if row.saturated {
        facts.push(fact(
            "saturated",
            "forced syntax hid a low decision confidence",
        ));
    }
    let summary = match (&row.dialogue_act, &row.modality) {
        (Some(act), Some(modality)) => {
            format!("Read as {act} ({modality}), tone {}", row.social_tone)
        }
        (Some(act), None) => format!("Read as {act}, tone {}", row.social_tone),
        _ => format!("Read a message, tone {}", row.social_tone),
    };
    Receipt {
        view: LabReceipt {
            id: format!("perceive:{}", row.decision_id),
            stage: LabStage::Perceive,
            at: row.created_at_secs,
            room_id: row.room_id,
            message_id: row.message_id,
            decision: row.cascade_action.clone(),
            acted: verdict == Some(Verdict::Accept),
            gate_decision: verdict.is_some(),
            summary,
            anomaly: verdict != Some(Verdict::Accept) || row.saturated || span_failure,
            numbers,
            facts,
            label: None,
        },
    }
}

fn room_of(scope: &str) -> Option<i64> {
    scope.strip_prefix("room:").and_then(|id| id.parse().ok())
}

/// The message a routing read: Focus names its turn `msg-<id>` in the summary.
fn message_of(summary: &str) -> Option<i64> {
    let digits: String = summary
        .split("msg-")
        .nth(1)?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The numbers behind a routing: its posteriors against the router's cutoffs, the lead over
/// the runner-up, stickiness, and the top frames' posteriors.
fn focus_numbers(math: &RouteMath, router: &RouterThresholds) -> Vec<LabNumber> {
    let mut numbers = Vec::new();
    if let Some(posterior) = math.posterior {
        numbers.push(number(
            "posterior",
            posterior,
            Some(router.attach_threshold),
        ));
    }
    if let Some(posterior_new) = math.posterior_new {
        numbers.push(number(
            "posterior_new",
            posterior_new,
            Some(router.new_topic_threshold),
        ));
    }
    if let Some(gate) = &math.gate {
        let mut frames = gate.frames.clone();
        frames.sort_by(|a, b| b.posterior.total_cmp(&a.posterior));
        if let [best, second, ..] = frames.as_slice() {
            numbers.push(number(
                "margin",
                best.posterior - second.posterior,
                Some(router.min_margin),
            ));
        }
        numbers.push(number("stickiness_kappa", gate.kappa, None));
        for frame in frames.iter().take(3) {
            numbers.push(number(
                &format!("posterior:{}", frame.frame_id),
                frame.posterior,
                None,
            ));
        }
    }
    if let Some(confidence) = math.confidence {
        numbers.push(number("reading_confidence", confidence, None));
    }
    if let Some(depth) = math.stack_depth {
        numbers.push(number(
            "stack_depth",
            count(i64::try_from(depth).unwrap_or(i64::MAX)),
            None,
        ));
    }
    numbers
}

/// A Focus event. Routings carry the router's numbers; task syncs and sweeps are listed for
/// context but are not gate decisions.
pub(crate) fn focus(
    row: &FocusEventRow,
    math: Option<&RouteMath>,
    router: &RouterThresholds,
) -> Receipt {
    let id = format!("focus:{}", row.id);
    let room_id = room_of(&row.scope_id);
    let Some(math) = math else {
        return Receipt {
            view: LabReceipt {
                id,
                stage: LabStage::Focus,
                at: row.created_at_secs,
                room_id,
                message_id: None,
                decision: row.kind.clone(),
                acted: false,
                gate_decision: false,
                summary: row.summary.clone(),
                anomaly: false,
                numbers: Vec::new(),
                facts: Vec::new(),
                label: None,
            },
        };
    };
    let numbers = focus_numbers(math, router);
    let mut facts = Vec::new();
    if let Some(frame) = &math.frame_id {
        facts.push(fact("frame", frame.clone()));
    }
    if math.switched {
        facts.push(fact("switched", "focus moved to another frame"));
    }
    if let Some(act) = &math.speech_act {
        facts.push(fact("speech_act", act.clone()));
    }
    if let Some(reason) = &math.reason {
        facts.push(fact("reason", reason.clone()));
    }
    if math.gate.is_none() {
        facts.push(fact(
            "replay",
            "coarse (kept before gate inputs were recorded)",
        ));
    }
    Receipt {
        view: LabReceipt {
            id,
            stage: LabStage::Focus,
            at: row.created_at_secs,
            room_id,
            message_id: message_of(&row.summary),
            decision: math.route.as_str().to_owned(),
            acted: math.route != Route::Abstain,
            gate_decision: true,
            summary: row.summary.clone(),
            anomaly: math.route == Route::Abstain,
            numbers,
            facts,
            label: None,
        },
    }
}

/// A Beliefs receipt: an ask taken down (or found closed), or one only marked stale.
pub(crate) fn beliefs(row: &BeliefsReceiptRow) -> Receipt {
    let acted = matches!(row.outcome.as_str(), "withdrawn" | "already_closed");
    let mut facts = vec![fact("task", format!("T-{}", row.task_id))];
    if !row.note.is_empty() {
        facts.push(fact("settled_by", row.note.clone()));
    }
    Receipt {
        view: LabReceipt {
            id: format!("beliefs:{}", row.event_id),
            stage: LabStage::Revision,
            at: row.at_secs,
            room_id: None,
            message_id: None,
            decision: row.outcome.clone(),
            acted,
            gate_decision: true,
            summary: row.label.clone(),
            anomaly: !acted,
            numbers: Vec::new(),
            facts,
            label: None,
        },
    }
}

/// A Wake receipt: the gate's verdict on a room's batch, its value against its cost, and,
/// once the turn ended, whether the verdict agreed with it (a disagreement is an anomaly).
pub(crate) fn wake(row: &WakeReceiptRow) -> Receipt {
    use opensecond_plugin_wake::lab::{disagrees, receipt_of, would_wake};

    let threshold = row.measured_cost + row.base_cost;
    let mut numbers = vec![
        number("benefit", row.benefit, Some(threshold)),
        number("measured_cost", row.measured_cost, None),
        number("base_cost", row.base_cost, None),
        number("events", count(row.event_count), None),
    ];
    if let Some(tools) = row.tool_count {
        numbers.push(number("tool_count", count(tools), None));
    }
    let mut facts = vec![
        fact("mode", row.mode.clone()),
        fact("applied", row.applied.clone()),
        fact("kinds", row.kinds.clone()),
    ];
    if row.quiet {
        facts.push(fact("quiet", "quiet hours"));
    }
    if let Some(outcome) = &row.outcome {
        facts.push(fact("outcome", outcome.clone()));
    }
    if let Some(detail) = receipt_of(&row.detail_json) {
        if let Some(why) = detail.override_reason {
            facts.push(fact("override", why));
        }
        for event in detail.events.iter().take(3) {
            numbers.push(number(&format!("p:{}", event.kind), event.p, None));
            facts.push(fact(
                &format!("event:{}", event.event_id),
                event.reason.clone(),
            ));
        }
    }
    let outcome = row.outcome.as_deref();
    let summary = format!(
        "{} for {} event{} ({}){}",
        match row.verdict.as_str() {
            "wake" => "Worth a turn",
            "ask" => "Worth one question",
            "defer" => "Could wait",
            _ => "Below the floor",
        },
        row.event_count,
        if row.event_count == 1 { "" } else { "s" },
        row.kinds,
        outcome.map_or_else(String::new, |o| format!(
            ": the turn {}",
            o.replace('_', " ")
        )),
    );
    Receipt {
        view: LabReceipt {
            id: format!("wake:{}", row.receipt_id),
            stage: LabStage::Wake,
            at: row.created_at_secs,
            room_id: Some(row.room_id),
            message_id: row.message_id,
            decision: row.verdict.clone(),
            acted: would_wake(&row.verdict),
            gate_decision: true,
            summary,
            anomaly: disagrees(&row.verdict, outcome).unwrap_or(false),
            numbers,
            facts,
            label: None,
        },
    }
}

/// A Compact receipt: what `opensecond-compact`'s trigger decided for one turn, with the token,
/// cache and USD numbers behind it (`None` when the row carries no stored receipt).
pub(crate) fn compact(row: &CompactTurnRow) -> Option<Receipt> {
    let raw = row.receipt_json.as_deref()?;
    let detail = compact_receipt_of(raw)?;
    let id = row.message_id.map_or_else(
        || format!("compact:{}:row-{}", row.room_id, row.id),
        |msg| format!("compact:{}:{msg}", row.room_id),
    );
    let numbers = detail
        .numbers
        .into_iter()
        .map(|n| number(&n.key, n.value, n.threshold))
        .collect();
    let mut facts = vec![fact("mode", row.mode.clone())];
    facts.extend(detail.facts.into_iter().map(|f| fact(&f.key, f.value)));
    Some(Receipt {
        view: LabReceipt {
            id,
            stage: LabStage::Compact,
            at: row.at_secs,
            room_id: Some(row.room_id),
            message_id: row.message_id,
            decision: detail.decision,
            acted: detail.acted,
            gate_decision: true,
            summary: detail.summary,
            anomaly: detail.anomaly,
            numbers,
            facts,
            label: None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perceive_row(action: &str, confidence: f64) -> PerceiveDecisionRow {
        PerceiveDecisionRow {
            decision_id: "d-1".to_owned(),
            room_id: Some(1),
            message_id: Some(7),
            social_tone: "neutral".to_owned(),
            dialogue_act: Some("inform".to_owned()),
            modality: Some("fact".to_owned()),
            cascade_action: action.to_owned(),
            calibrated_confidence: confidence,
            mutated_claims: 1,
            quarantined_claims: 0,
            requires_escalation: action == "escalate",
            saturated: false,
            decision_json: "{}".to_owned(),
            created_at_secs: 100,
        }
    }

    #[test]
    fn a_perceive_escalation_is_an_anomaly_with_its_cutoffs() {
        let cascade = CascadeThresholds::current(None);
        let receipt = perceive(&perceive_row("escalate", 0.6), None, &cascade);
        assert_eq!(receipt.view.id, "perceive:d-1");
        assert!(receipt.view.anomaly);
        assert!(!receipt.view.acted);
        assert!(receipt.view.gate_decision);
        let confidence = &receipt.view.numbers[0];
        assert_eq!(confidence.key, "calibrated_confidence");
        assert_eq!(confidence.threshold, Some(cascade.tau_high));
        assert!(receipt.matches("inform"));
        assert!(!receipt.matches("joke"));
    }

    #[test]
    fn a_routing_names_the_message_it_read() {
        assert_eq!(message_of("Routed turn msg-42 -> attach"), Some(42));
        assert_eq!(message_of("Synced task T-1"), None);
        assert_eq!(message_of("Abstained on msg-: none"), None);
    }

    #[test]
    fn focus_syncs_are_listed_but_not_decisions() {
        let row = FocusEventRow {
            id: 3,
            scope_id: "room:2".to_owned(),
            kind: "task_synced".to_owned(),
            summary: "Synced task T-1".to_owned(),
            payload_json: "{}".to_owned(),
            created_at_secs: 5,
        };
        let receipt = focus(&row, None, &RouterThresholds::current(None));
        assert!(!receipt.view.gate_decision);
        assert_eq!(receipt.view.room_id, Some(2));
        assert_eq!(receipt.view.decision, "task_synced");
    }

    fn wake_row(verdict: &str, outcome: Option<&str>) -> WakeReceiptRow {
        WakeReceiptRow {
            receipt_id: "1-10-12-3".to_owned(),
            room_id: 1,
            created_at_secs: 100,
            mode: "shadow".to_owned(),
            verdict: verdict.to_owned(),
            applied: "wake".to_owned(),
            event_count: 3,
            kinds: "recheck,rollup".to_owned(),
            benefit: 0.4,
            measured_cost: 0.1,
            base_cost: 2.0,
            quiet: false,
            message_id: Some(77),
            outcome: outcome.map(str::to_owned),
            tool_count: Some(0),
            detail_json: "{}".to_owned(),
        }
    }

    #[test]
    fn a_wake_drop_on_a_quiet_turn_agrees_and_on_a_reply_is_an_anomaly() {
        let quiet = wake(&wake_row("drop", Some("no_reply")));
        assert_eq!(quiet.view.id, "wake:1-10-12-3");
        assert_eq!(quiet.view.stage, LabStage::Wake);
        assert!(!quiet.view.acted);
        assert!(!quiet.view.anomaly);
        assert_eq!(quiet.view.message_id, Some(77));
        assert_eq!(quiet.view.numbers[0].threshold, Some(2.1));
        assert!(quiet.view.summary.contains("Below the floor for 3 events"));
        assert!(wake(&wake_row("drop", Some("replied"))).view.anomaly);
        assert!(!wake(&wake_row("wake", None)).view.anomaly);
    }

    #[test]
    fn a_stale_mark_is_deferred_and_a_withdrawal_acts() {
        let mut row = BeliefsReceiptRow {
            event_id: "e-1".to_owned(),
            task_id: 9,
            outcome: "withdrawn".to_owned(),
            label: "Ship it?".to_owned(),
            note: "T-9 closed".to_owned(),
            at_secs: 1,
        };
        assert!(beliefs(&row).view.acted);
        row.outcome = "may_be_stale".to_owned();
        let stale = beliefs(&row);
        assert!(!stale.view.acted);
        assert!(stale.view.anomaly);
    }

    #[test]
    fn compact_receipt_parses_numbers_facts_and_skips_unscored_rows() {
        let mut row = CompactTurnRow {
            id: 4,
            room_id: 12,
            session_id: Some("s-1".to_owned()),
            turn_index: 3,
            message_id: Some(88),
            at_secs: 1_700_000_000,
            mode: "shadow".to_owned(),
            model: Some("claude-opus-5-5".to_owned()),
            input_tokens: 100,
            cache_read_tokens: 9_000,
            cache_write_tokens: 900,
            cache_write_1h_tokens: 0,
            output_tokens: 250,
            api_calls: 1,
            context_tokens: 10_000,
            compacted: false,
            fresh_session: false,
            decision: Some("fire".to_owned()),
            action: Some("cold_reset_checkpoint".to_owned()),
            net_saving_usd: Some(0.45),
            tokens_saved_per_turn: Some(7_000),
            receipt_json: Some(
                r#"{"decision":"fire","acted":false,"summary":"Would start fresh","anomaly":true,"numbers":[{"key":"net_saving_usd","value":0.45,"threshold":0.0}],"facts":[{"key":"action","value":"cold_reset_checkpoint"}]}"#
                    .to_owned(),
            ),
        };
        let r = compact(&row).expect("scored row produces receipt");
        assert_eq!(r.view.id, "compact:12:88");
        assert_eq!(r.view.stage, LabStage::Compact);
        assert_eq!(r.view.decision, "fire");
        assert!(!r.view.acted);
        assert!(r.view.anomaly);
        assert!(r.view.gate_decision);
        assert_eq!(r.view.facts[0].key, "mode");
        assert_eq!(r.view.facts[0].value, "shadow");
        assert_eq!(r.view.numbers[0].threshold, Some(0.0));

        row.message_id = None;
        assert_eq!(
            compact(&row).expect("fallback id").view.id,
            "compact:12:row-4"
        );

        row.receipt_json = None;
        assert!(compact(&row).is_none());
    }
}
