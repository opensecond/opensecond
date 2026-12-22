//! The shadow scoreboard and the cost-constant fit, over kept receipts (pure).
//!
//! In Shadow mode every gated batch woke the room for real, so each receipt meets the label
//! the gate is judged by: did that turn reply (or use tools before a quiet `NO_REPLY`: it
//! worked), or end `NO_REPLY` having done nothing? The gate *would have* spent a turn when its
//! verdict was wake or ask:
//!
//! | gate would    | real turn replied | real turn `NO_REPLY` |
//! |---------------|-------------------|----------------------|
//! | wake / ask    | true wake         | wasted wake          |
//! | defer / drop  | missed (delayed)  | saved                |
//!
//! "Missed" overstates the harm: a deferred batch wakes at most a bucket's 15 minutes later, a
//! dropped one at the room's next wake (6 hours at most). The fit
//! ([`opensecond_wake::fit_cost_constants`]) picks `base_cost` and `quiet_hours_penalty` to
//! minimise `λ_FP · wasted + λ_FN · missed` (`λ_FN = 5`), and both are set against an
//! equal-budget random gate, whose precision is the base rate of replies.

use opensecond_wake::{Confusion, FitConfig, FitReport, FitSample, fit_cost_constants};
use serde::Serialize;

use crate::gate::Outcome;
use crate::store::ReceiptRow;

/// How the gate's verdicts compare with the real outcomes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    /// Receipts joined to a reply or `NO_REPLY`.
    pub joined: u64,
    /// Of those, real turns that replied or worked quietly (tools, then `NO_REPLY`).
    pub replied: u64,
    /// Of those, the ones that worked quietly.
    pub worked: u64,
    /// The gate's verdicts on the joined receipts: wake.
    pub would_wake: u64,
    /// Ask.
    pub would_ask: u64,
    /// Defer.
    pub would_defer: u64,
    /// Drop.
    pub would_drop: u64,
    /// Wakes applied with Ask framing.
    pub applied_ask: u64,
    /// Applied Ask turns that replied or worked.
    pub ask_replied: u64,
    /// Applied Ask turns that ended `NO_REPLY`.
    pub ask_no_reply: u64,
    /// Against the real outcomes.
    pub confusion: Confusion,
}

impl Score {
    /// `NO_REPLY` share of the real wakes.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "receipt counts are far below 2^52"
    )]
    pub fn real_no_reply_rate(&self) -> Option<f64> {
        (self.joined > 0).then(|| (self.joined - self.replied) as f64 / self.joined as f64)
    }

    /// Precision of an equal-budget random gate: the base rate of replies.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "receipt counts are far below 2^52"
    )]
    pub fn random_precision(&self) -> Option<f64> {
        (self.joined > 0).then(|| self.replied as f64 / self.joined as f64)
    }
}

/// The joined receipts of `rows`: those whose turn replied or ended `NO_REPLY`.
fn joined(rows: &[ReceiptRow]) -> impl Iterator<Item = (&ReceiptRow, bool)> {
    rows.iter().filter_map(|row| match row.outcome {
        Some(Outcome::Replied | Outcome::Worked) => Some((row, true)),
        Some(Outcome::NoReply) => Some((row, false)),
        Some(Outcome::Cut) | None => None,
    })
}

/// The scoreboard over `rows`.
#[must_use]
pub fn score(rows: &[ReceiptRow]) -> Score {
    let mut s = Score::default();
    for (row, replied) in joined(rows) {
        s.joined += 1;
        if replied {
            s.replied += 1;
        }
        if row.outcome == Some(Outcome::Worked) {
            s.worked += 1;
        }
        match row.receipt.verdict {
            crate::gate::Verdict::Wake => s.would_wake += 1,
            crate::gate::Verdict::Ask => s.would_ask += 1,
            crate::gate::Verdict::Defer => s.would_defer += 1,
            crate::gate::Verdict::Drop => s.would_drop += 1,
        }
        if row.receipt.applied == crate::gate::Applied::Ask {
            s.applied_ask += 1;
            if replied {
                s.ask_replied += 1;
            } else {
                s.ask_no_reply += 1;
            }
        }
        let woke = row.receipt.verdict.wakes();
        match (woke, replied) {
            (true, true) => s.confusion.true_wakes += 1,
            (true, false) => s.confusion.wasted_wakes += 1,
            (false, true) => s.confusion.missed += 1,
            (false, false) => s.confusion.saved += 1,
        }
    }
    s
}

/// The fit samples of `rows`: one per joined receipt.
#[must_use]
pub fn samples(rows: &[ReceiptRow]) -> Vec<FitSample> {
    joined(rows)
        .map(|(row, replied)| FitSample {
            benefit: row.receipt.benefit,
            measured_cost: row.receipt.measured_cost,
            quiet: row.receipt.quiet,
            acted: replied,
        })
        .collect()
}

/// Counts `(daytime, quiet_hours)` fit samples.
#[must_use]
pub fn sample_counts(samples: &[FitSample]) -> (u64, u64) {
    let mut daytime = 0_u64;
    let mut quiet = 0_u64;
    for sample in samples {
        if sample.quiet {
            quiet += 1;
        } else {
            daytime += 1;
        }
    }
    (daytime, quiet)
}

/// Fits `base_cost` and `quiet_hours_penalty` to `rows`, against the constants in effect.
#[must_use]
pub fn fit(rows: &[ReceiptRow], current_base: f64, current_quiet: f64) -> FitReport {
    fit_with_config(rows, current_base, current_quiet, &FitConfig::default())
}

/// Fits `base_cost` and `quiet_hours_penalty` to `rows` under a caller-supplied [`FitConfig`].
#[must_use]
pub fn fit_with_config(
    rows: &[ReceiptRow],
    current_base: f64,
    current_quiet: f64,
    cfg: &FitConfig,
) -> FitReport {
    fit_cost_constants(&samples(rows), current_base, current_quiet, cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::{Applied, GateReceipt, Verdict, WakeMode};

    fn row(verdict: Verdict, outcome: Option<Outcome>, benefit: f64) -> ReceiptRow {
        ReceiptRow {
            receipt: GateReceipt {
                receipt_id: "r".to_owned(),
                room_id: 1,
                at: 0,
                mode: WakeMode::Shadow,
                verdict,
                applied: Applied::Wake,
                override_reason: None,
                events: Vec::new(),
                benefit,
                measured_cost: 0.0,
                base_cost: 2.0,
                quiet: false,
                bucket_due: false,
                leases: Vec::new(),
            },
            message_id: Some(1),
            outcome,
            tool_count: Some(0),
        }
    }

    #[test]
    fn scoreboard_counts_against_real_outcomes() {
        let mut ask_row = row(Verdict::Ask, Some(Outcome::Replied), 2.0);
        ask_row.receipt.applied = Applied::Ask;
        let mut ask_no_row = row(Verdict::Ask, Some(Outcome::NoReply), 1.5);
        ask_no_row.receipt.applied = Applied::Ask;
        let rows = vec![
            row(Verdict::Wake, Some(Outcome::Replied), 5.0),
            row(Verdict::Wake, Some(Outcome::NoReply), 3.0),
            row(Verdict::Drop, Some(Outcome::NoReply), 0.1),
            row(Verdict::Defer, Some(Outcome::Replied), 1.0),
            ask_row,
            ask_no_row,
            row(Verdict::Wake, None, 9.0),
            row(Verdict::Wake, Some(Outcome::Cut), 9.0),
        ];
        let s = score(&rows);
        assert_eq!(s.joined, 6);
        assert_eq!(s.replied, 3);
        assert_eq!(s.applied_ask, 2);
        assert_eq!(s.ask_replied, 1);
        assert_eq!(s.ask_no_reply, 1);
        assert_eq!(s.confusion.true_wakes, 2);
        assert_eq!(s.confusion.wasted_wakes, 2);
        assert_eq!(s.confusion.missed, 1);
        assert_eq!(s.confusion.saved, 1);
        assert_eq!(s.real_no_reply_rate(), Some(0.5));
        assert_eq!(samples(&rows).len(), 6);
        assert_eq!(sample_counts(&samples(&rows)), (6, 0));
    }
}
