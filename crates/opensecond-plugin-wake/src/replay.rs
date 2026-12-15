//! Offline replay (pure): past event wakes, with the outcome each turn had, run through a
//! fresh gate in time order as shadow mode would have seen them. Each batch is decided, then
//! its real outcome joins and calibrates the gate before the next one, so the replay measures
//! the online learner, not a model fitted on its own test set.
//!
//! What comes out is the shadow scoreboard, what Active mode would have held back (the
//! always-wake kinds still wake), and the cost constants fitted to the replayed receipts.

use opensecond_core::{MessageId, RoomId};
use opensecond_wake::FitReport;
use serde::{Deserialize, Serialize};

use crate::gate::{Gate, GateConfig, GateEvent, GateInput, Outcome, Verdict, WakeMode};
use crate::report::{self, Score};
use crate::store::ReceiptRow;

/// One past event, as it was told.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PastEvent {
    /// Its id (any id unique in the replay).
    pub id: i64,
    /// Its kind.
    pub kind: String,
    /// Its text.
    pub text: String,
    /// When it was told (epoch seconds).
    pub at: i64,
}

/// One past wake: the batch a room woke for, and how its turn ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PastWake {
    /// The room.
    pub room: i64,
    /// The event message the turn read.
    pub message_id: i64,
    /// When the room woke (epoch seconds).
    pub at: i64,
    /// The events, oldest first.
    pub events: Vec<PastEvent>,
    /// The room's wakes in the hour before.
    pub wakes_last_hour: u32,
    /// Quiet hours.
    pub quiet: bool,
    /// `replied`, `worked`, `no_reply` or `cut`.
    pub outcome: String,
    /// When the turn ended (epoch seconds), if known.
    #[serde(default)]
    pub ended_at: Option<i64>,
}

/// What Active mode would have done with the replayed wakes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveCounts {
    /// Wakes Active would have held back (deferred or dropped, no always-wake kind).
    pub held: u64,
    /// Of those, turns that really ended `NO_REPLY`: turns saved.
    pub saved_no_reply: u64,
    /// Of those, turns that replied or worked: delayed (a deferral by at most the bucket's
    /// wait, a drop until the room's next wake or the digest).
    pub delayed: u64,
    /// Of the delayed, the ones dropped rather than deferred.
    pub dropped: u64,
    /// Wakes Active would have framed as a question.
    pub asked: u64,
}

/// One event kind's verdicts in a replay, and what the skipped ones' turns really did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KindCounts {
    /// The kind.
    pub kind: String,
    /// Batches with it the gate would wake for.
    pub wake: u64,
    /// Would ask about.
    pub ask: u64,
    /// Would defer.
    pub defer: u64,
    /// Would drop.
    pub drop: u64,
    /// Deferred or dropped, and the turn replied or worked.
    pub missed: u64,
    /// Deferred or dropped, and the turn ended `NO_REPLY`.
    pub saved: u64,
}

/// A replay's result.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayReport {
    /// Wakes replayed.
    pub wakes: u64,
    /// Turns that ended `NO_REPLY` with no tool.
    pub no_reply: u64,
    /// The shadow scoreboard (would-wake against the real outcomes).
    pub score: Score,
    /// What Active mode would have done.
    pub active: ActiveCounts,
    /// The cost constants fitted to the replayed receipts.
    pub fit: FitReport,
    /// Verdicts and outcomes per event kind.
    pub kinds: Vec<KindCounts>,
}

fn at(secs: i64) -> jiff::Timestamp {
    jiff::Timestamp::from_second(secs).unwrap_or(jiff::Timestamp::UNIX_EPOCH)
}

/// Replays `wakes` (any order; sorted by time) through a fresh shadow gate with `config`.
#[must_use]
pub fn replay(wakes: &[PastWake], config: &GateConfig) -> ReplayReport {
    let mut wakes: Vec<&PastWake> = wakes.iter().collect();
    wakes.sort_by_key(|w| (w.at, w.message_id));
    let shadow = GateConfig {
        mode: WakeMode::Shadow,
        ..config.clone()
    };
    let mut gate = Gate::new(shadow, None);
    let mut rows = Vec::with_capacity(wakes.len());
    let mut active = ActiveCounts::default();
    let mut kinds: std::collections::BTreeMap<String, KindCounts> =
        std::collections::BTreeMap::new();
    let mut no_reply = 0;
    let mut last_prune = wakes.first().map_or(0, |w| w.at);
    for wake in wakes {
        if wake.at - last_prune >= 3_600 {
            gate.prune(at(wake.at));
            last_prune = wake.at;
        }
        let room = RoomId::new(wake.room);
        let input = GateInput {
            room,
            events: wake
                .events
                .iter()
                .map(|e| GateEvent {
                    id: e.id,
                    kind: e.kind.clone(),
                    text: e.text.clone(),
                    at: at(e.at),
                })
                .collect(),
            now: at(wake.at),
            wakes_last_hour: wake.wakes_last_hour,
            quiet: wake.quiet,
        };
        let receipt = gate.decide(&input);
        let message = MessageId::new(wake.message_id);
        drop(gate.posted(room, message));
        let outcome = Outcome::from_name(&wake.outcome).unwrap_or(Outcome::Cut);
        drop(gate.outcome(message, outcome, at(wake.ended_at.unwrap_or(wake.at))));
        if outcome == Outcome::NoReply {
            no_reply += 1;
        }

        for kind in receipt.kinds() {
            let counts = kinds.entry(kind).or_default();
            match receipt.verdict {
                Verdict::Wake => counts.wake += 1,
                Verdict::Ask => counts.ask += 1,
                Verdict::Defer => counts.defer += 1,
                Verdict::Drop => counts.drop += 1,
            }
            if !receipt.verdict.wakes() {
                match outcome {
                    Outcome::NoReply => counts.saved += 1,
                    Outcome::Replied | Outcome::Worked => counts.missed += 1,
                    Outcome::Cut => {}
                }
            }
        }
        let always = receipt
            .events
            .iter()
            .any(|e| config.always_wake_kinds.contains(&e.kind));
        match receipt.verdict {
            Verdict::Defer | Verdict::Drop if !always => {
                active.held += 1;
                match outcome {
                    Outcome::NoReply => active.saved_no_reply += 1,
                    Outcome::Replied | Outcome::Worked => {
                        active.delayed += 1;
                        if receipt.verdict == Verdict::Drop {
                            active.dropped += 1;
                        }
                    }
                    Outcome::Cut => {}
                }
            }
            Verdict::Ask if !always => active.asked += 1,
            _ => {}
        }
        rows.push(ReceiptRow {
            receipt,
            message_id: Some(wake.message_id),
            outcome: Some(outcome),
            tool_count: None,
        });
    }
    let fit = report::fit(&rows, config.voc.base_cost, config.voc.quiet_hours_penalty);
    ReplayReport {
        wakes: u64::try_from(rows.len()).unwrap_or(u64::MAX),
        no_reply,
        score: report::score(&rows),
        active,
        fit,
        kinds: kinds
            .into_iter()
            .map(|(kind, counts)| KindCounts { kind, ..counts })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wake(i: i64, kind: &str, outcome: &str) -> PastWake {
        let t = 1_796_900_000 + i * 600;
        PastWake {
            room: 1,
            message_id: 1_000 + i,
            at: t,
            events: vec![PastEvent {
                id: i,
                kind: kind.to_owned(),
                text: format!("{kind} {i}"),
                at: t - 100,
            }],
            wakes_last_hour: 0,
            quiet: false,
            outcome: outcome.to_owned(),
            ended_at: Some(t + 30),
        }
    }

    #[test]
    fn replay_learns_online_and_counts_what_active_would_hold() {
        let mut wakes: Vec<PastWake> = (0..30).map(|i| wake(i, "recheck", "no_reply")).collect();
        wakes.extend((30..40).map(|i| wake(i, "ask", "replied")));
        let report = replay(&wakes, &GateConfig::default());
        assert_eq!(report.wakes, 40);
        assert_eq!(report.no_reply, 30);
        assert_eq!(report.score.joined, 40);
        assert!(report.active.saved_no_reply > 0, "{report:?}");
        assert_eq!(report.active.delayed, 0, "asks always wake");
        let recheck = report.kinds.iter().find(|k| k.kind == "recheck").unwrap();
        assert!(recheck.saved > 0);
    }
}
