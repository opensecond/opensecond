//! The scoreboard: the window's receipts counted, judged by the owner's labels, and set
//! against an equal-budget random baseline.

use opensecond_api::lab::{
    LabBaseline, LabBeliefsScore, LabCompactScore, LabFocusScore, LabLabelScore, LabPerceiveScore,
    LabScoreboard, LabVerdict, LabWakeScore,
};

use crate::host::{CompactTurnRow, WakeReceiptRow};
use crate::math::{Route, Verdict, compact_receipt_of, disagrees, would_wake};
use crate::receipts::Receipt;
use crate::service::{Collected, Window};

fn n(v: usize) -> u64 {
    u64::try_from(v).unwrap_or(u64::MAX)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "counts of receipts are far below 2^52"
)]
fn ratio(part: usize, whole: usize) -> Option<f64> {
    (whole > 0).then(|| part as f64 / whole as f64)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "counts of receipts are far below 2^52"
)]
fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

/// `SplitMix64`: a small, well-mixed generator, so the pick is reproducible anywhere.
#[derive(Clone, Debug)]
pub(crate) struct SplitMix64(u64);

impl SplitMix64 {
    pub(crate) const fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub(crate) const fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..bound` (`bound > 0`), without modulo bias.
    pub(crate) fn below(&mut self, bound: usize) -> usize {
        let bound = n(bound);
        let zone = u64::MAX - u64::MAX % bound;
        loop {
            let x = self.next_u64();
            if x < zone {
                return usize::try_from(x % bound).unwrap_or(0);
            }
        }
    }
}

/// The seed of a window's pick: its start and how many candidates it has.
pub(crate) fn seed_of(since_secs: i64, candidates: usize) -> u64 {
    SplitMix64::new(since_secs.unsigned_abs() ^ (n(candidates) << 32)).next_u64()
}

/// `k` distinct indices of `0..len`, picked by a partial Fisher-Yates shuffle.
pub(crate) fn pick(len: usize, k: usize, seed: u64) -> Vec<usize> {
    let mut rng = SplitMix64::new(seed);
    let mut order: Vec<usize> = (0..len).collect();
    let k = k.min(len);
    for i in 0..k {
        let j = i + rng.below(len - i);
        order.swap(i, j);
    }
    order.truncate(k);
    order
}

/// Whether a labeled receipt should have been acted on.
pub(crate) fn truth(receipt: &Receipt) -> Option<bool> {
    receipt
        .view
        .label
        .as_ref()
        .map(|label| label.verdict.should_act(receipt.view.acted))
}

/// Precision of `acted` against the labels.
pub(crate) fn precision<'a>(
    labeled: impl Iterator<Item = (bool, &'a Receipt)>,
) -> (Option<f64>, usize) {
    let mut acted = 0;
    let mut good = 0;
    for (was_acted, receipt) in labeled {
        if let Some(truth) = truth(receipt)
            && was_acted
        {
            acted += 1;
            good += usize::from(truth);
        }
    }
    (ratio(good, acted), acted)
}

pub(crate) fn scoreboard(window: Window, collected: &Collected) -> LabScoreboard {
    let receipts = collected.receipts();

    let mut perceive = LabPerceiveScore::default();
    let mut confidences = Vec::new();
    let mut latencies = Vec::new();
    for (row, math) in &collected.perceive {
        perceive.decisions += 1;
        match Verdict::from_label(&row.cascade_action) {
            Some(Verdict::Accept) => perceive.accept += 1,
            Some(Verdict::Escalate) => perceive.escalate += 1,
            Some(Verdict::Abstain) => perceive.abstain += 1,
            None => {}
        }
        perceive.saturated += u64::from(row.saturated);
        confidences.push(row.calibrated_confidence);
        if let Some(latency) = math.as_ref().and_then(|m| m.latency_ms) {
            latencies.push(latency);
        }
    }
    perceive.mean_confidence = mean(&confidences);
    perceive.mean_latency_ms = mean(&latencies);

    let mut focus = LabFocusScore {
        events: n(collected.focus.len()),
        ..LabFocusScore::default()
    };
    let mut posteriors = Vec::new();
    for math in collected.focus.iter().filter_map(|(_, math)| math.as_ref()) {
        focus.routed += 1;
        match math.route {
            Route::Attach => {
                focus.attach += 1;
                focus.switches += u64::from(math.switched);
                if let Some(p) = math.posterior {
                    posteriors.push(p);
                }
            }
            Route::Candidate => focus.candidates += 1,
            Route::Abstain => focus.abstain += 1,
        }
    }
    focus.mean_posterior = mean(&posteriors);

    let mut beliefs = LabBeliefsScore {
        receipts: n(collected.beliefs.len()),
        ..LabBeliefsScore::default()
    };
    for row in &collected.beliefs {
        match row.outcome.as_str() {
            "withdrawn" => beliefs.withdrawn += 1,
            "already_closed" => beliefs.already_closed += 1,
            "may_be_stale" => beliefs.may_be_stale += 1,
            _ => {}
        }
    }
    if let Some(state) = collected.state {
        beliefs.linked_entities = state.linked_entities;
        beliefs.open_asks = state.open_asks;
        beliefs.active_claims = state.active_claims;
        beliefs.held_claims = state.held_claims;
        beliefs.revisions = state.superseded_claims;
        beliefs.invalidations = state.retracted_claims;
        beliefs.contested = state.contested_claims;
    }

    let wake = LabWakeScore {
        event_turns: collected.wake.event_turns,
        quiet_turns: collected.wake.quiet_turns,
        no_reply_rate: ratio(
            usize::try_from(collected.wake.quiet_turns).unwrap_or(usize::MAX),
            usize::try_from(collected.wake.event_turns).unwrap_or(usize::MAX),
        )
        .map(|r| r.min(1.0)),
        ..wake_gate_counts(&collected.wake_receipts)
    };
    let compact = compact_score(&collected.compact_turns);

    let mut candidates: Vec<&Receipt> = receipts.iter().filter(|r| r.view.gate_decision).collect();
    candidates.sort_by(|a, b| a.view.id.cmp(&b.view.id));
    let labels = label_score(&candidates);
    let baseline = baseline(window, &candidates);

    LabScoreboard {
        days: window.days,
        since: window.since_secs(),
        receipts: n(receipts.len()),
        perceive,
        focus,
        beliefs,
        wake,
        compact,
        labels,
        baseline,
        thresholds: collected.thresholds(),
    }
}

/// Before/after Compact stats in the window (`shadow` vs `active`).
#[expect(
    clippy::cast_precision_loss,
    reason = "token sums stay far below 2^52; means and ratios need no more precision"
)]
fn compact_score(rows: &[CompactTurnRow]) -> LabCompactScore {
    let mut score = LabCompactScore::default();
    let (mut shadow_turns, mut shadow_prompt, mut shadow_read) = (0_u64, 0_u64, 0_u64);
    let (mut active_turns, mut active_prompt, mut active_read) = (0_u64, 0_u64, 0_u64);
    for row in rows {
        score.turns += 1;
        if let Some(decision) = row.decision.as_deref() {
            score.scored += 1;
            if decision == "fire" {
                score.fired += 1;
                score.predicted_saving_usd += row.net_saving_usd.unwrap_or(0.0);
            }
        }
        if row
            .receipt_json
            .as_deref()
            .and_then(compact_receipt_of)
            .is_some_and(|r| r.acted)
        {
            score.acted += 1;
        }
        let non_neg = |v: i64| u64::try_from(v.max(0)).unwrap_or(0);
        let read = non_neg(row.cache_read_tokens);
        let prompt = non_neg(row.input_tokens)
            + read
            + non_neg(row.cache_write_tokens)
            + non_neg(row.cache_write_1h_tokens);
        match row.mode.as_str() {
            "shadow" => {
                shadow_turns += 1;
                shadow_prompt += prompt;
                shadow_read += read;
            }
            "active" => {
                active_turns += 1;
                active_prompt += prompt;
                active_read += read;
            }
            _ => {}
        }
    }
    if shadow_turns > 0 {
        score.shadow_tokens_per_turn = Some(shadow_prompt as f64 / shadow_turns as f64);
        score.shadow_cache_hit_rate =
            (shadow_prompt > 0).then(|| shadow_read as f64 / shadow_prompt as f64);
    }
    if active_turns > 0 {
        score.active_tokens_per_turn = Some(active_prompt as f64 / active_turns as f64);
        score.active_cache_hit_rate =
            (active_prompt > 0).then(|| active_read as f64 / active_prompt as f64);
    }
    score
}

/// The wake gate's receipts counted against what the real turns did.
fn wake_gate_counts(rows: &[WakeReceiptRow]) -> LabWakeScore {
    let mut score = LabWakeScore {
        gated: n(rows.len()),
        ..LabWakeScore::default()
    };
    for row in rows {
        if row.applied == "hold" {
            score.held += 1;
        }
        if would_wake(&row.verdict) {
            continue;
        }
        score.would_skip += 1;
        match disagrees(&row.verdict, row.outcome.as_deref()) {
            Some(false) => score.saved += 1,
            Some(true) => score.missed += 1,
            None => {}
        }
    }
    score
}

fn label_score(candidates: &[&Receipt]) -> LabLabelScore {
    let labeled: Vec<&&Receipt> = candidates
        .iter()
        .filter(|r| r.view.label.is_some())
        .collect();
    let right = labeled
        .iter()
        .filter(|r| {
            r.view
                .label
                .as_ref()
                .is_some_and(|l| l.verdict == LabVerdict::Right)
        })
        .count();
    let (precision, _) = precision(labeled.iter().map(|r| (r.view.acted, **r)));
    let should: Vec<&&&Receipt> = labeled.iter().filter(|r| truth(r) == Some(true)).collect();
    let recalled = should.iter().filter(|r| r.view.acted).count();
    LabLabelScore {
        labeled: n(labeled.len()),
        right: n(right),
        wrong: n(labeled.len() - right),
        agreement: ratio(right, labeled.len()),
        precision,
        recall: ratio(recalled, should.len()),
    }
}

fn baseline(window: Window, candidates: &[&Receipt]) -> LabBaseline {
    let budget = candidates.iter().filter(|r| r.view.acted).count();
    let seed = seed_of(window.since_secs(), candidates.len());
    let picked = pick(candidates.len(), budget, seed);
    let mut chosen = vec![false; candidates.len()];
    for i in &picked {
        chosen[*i] = true;
    }
    let (gate_precision, gate_labeled) = precision(candidates.iter().map(|r| (r.view.acted, *r)));
    let (random_precision, random_labeled) = precision(
        candidates
            .iter()
            .zip(&chosen)
            .map(|(r, chosen)| (*chosen, *r)),
    );
    let truths: Vec<bool> = candidates.iter().filter_map(|r| truth(r)).collect();
    LabBaseline {
        candidates: n(candidates.len()),
        budget: n(budget),
        seed,
        gate_precision,
        random_precision,
        base_rate: ratio(truths.iter().filter(|t| **t).count(), truths.len()),
        gate_labeled: n(gate_labeled),
        random_labeled: n(random_labeled),
    }
}

#[cfg(test)]
mod tests {
    use opensecond_api::lab::{LabLabel, LabReceipt, LabStage};

    use super::*;

    fn receipt(id: &str, acted: bool, verdict: Option<LabVerdict>) -> Receipt {
        Receipt {
            view: LabReceipt {
                id: id.to_owned(),
                stage: LabStage::Perceive,
                at: 0,
                room_id: None,
                message_id: None,
                decision: if acted { "accept_local" } else { "abstain" }.to_owned(),
                acted,
                gate_decision: true,
                summary: String::new(),
                anomaly: !acted,
                numbers: Vec::new(),
                facts: Vec::new(),
                label: verdict.map(|verdict| LabLabel {
                    receipt_id: id.to_owned(),
                    verdict,
                    note: None,
                    at: 0,
                }),
            },
        }
    }

    #[test]
    fn the_pick_is_reproducible_distinct_and_the_right_size() {
        let a = pick(50, 12, 7);
        assert_eq!(a, pick(50, 12, 7));
        assert_eq!(a.len(), 12);
        let mut sorted = a.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), 12);
        assert!(a.iter().all(|i| *i < 50));
        assert_ne!(a, pick(50, 12, 8));
        assert_eq!(pick(3, 10, 1).len(), 3);
        assert_eq!(pick(0, 4, 1), Vec::<usize>::new());
    }

    #[test]
    fn a_seed_depends_on_the_window_and_its_size() {
        assert_eq!(seed_of(100, 4), seed_of(100, 4));
        assert_ne!(seed_of(100, 4), seed_of(100, 5));
        assert_ne!(seed_of(100, 4), seed_of(101, 4));
    }

    #[test]
    fn labels_say_what_should_have_been_done() {
        assert!(LabVerdict::Right.should_act(true));
        assert!(!LabVerdict::Right.should_act(false));
        assert!(LabVerdict::WrongShouldWake.should_act(false));
        assert!(!LabVerdict::WrongStayQuiet.should_act(true));
        assert!(!LabVerdict::WrongCluster.should_act(true));
    }

    #[test]
    fn precision_recall_and_the_baseline_on_labeled_receipts() {
        let receipts = [
            receipt("perceive:a", true, Some(LabVerdict::Right)),
            receipt("perceive:b", true, Some(LabVerdict::WrongStayQuiet)),
            receipt("perceive:c", false, Some(LabVerdict::WrongShouldWake)),
            receipt("perceive:d", false, Some(LabVerdict::Right)),
            receipt("perceive:e", false, None),
        ];
        let refs: Vec<&Receipt> = receipts.iter().collect();
        let labels = label_score(&refs);
        assert_eq!(labels.labeled, 4);
        assert_eq!(labels.right, 2);
        assert_eq!(labels.precision, Some(0.5));
        assert_eq!(labels.recall, Some(0.5));
        assert_eq!(labels.agreement, Some(0.5));

        let window = Window::last(Some(7), "2026-12-10T00:00:00Z".parse().unwrap());
        let baseline = baseline(window, &refs);
        assert_eq!(baseline.candidates, 5);
        assert_eq!(baseline.budget, 2);
        assert_eq!(baseline.gate_precision, Some(0.5));
        assert_eq!(baseline.base_rate, Some(0.5));
        assert_eq!(baseline, super::baseline(window, &refs));
    }
}
