//! Tokens per turn and cache hit rate over a window, before (shadow) and after (active), with
//! what the shadow receipts predict acting would have saved.

use serde::{Deserialize, Serialize};

use crate::store::TurnRecord;

/// One group of turns' numbers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TurnStats {
    /// Turns in the group.
    pub turns: u64,
    /// Mean input tokens sent per turn (full price + cache reads + cache writes).
    pub prompt_tokens_per_turn: f64,
    /// Mean output tokens per turn.
    pub output_tokens_per_turn: f64,
    /// Mean model calls per turn.
    pub calls_per_turn: f64,
    /// Mean context after a turn.
    pub context_tokens_per_turn: f64,
    /// Cache reads over all input tokens sent (`read / (input + read + write)`).
    pub cache_hit_rate: f64,
    /// Turns the agent compacted its own transcript in.
    pub agent_compactions: u64,
    /// Turns that started a new session.
    pub fresh_sessions: u64,
    /// Scored turns.
    pub scored: u64,
    /// Scored turns that fired (the named action predicted a positive saving).
    pub fired: u64,
    /// Scored turns where the plugin actively reset the session from a checkpoint.
    pub acted: u64,
    /// Sum of the fired turns' predicted savings (USD at API prices).
    pub predicted_saving_usd: f64,
    /// Mean context tokens per turn the fired actions would not resend.
    pub predicted_tokens_saved_per_turn: f64,
    /// Fired turns whose receipt saw the cache do other than predicted.
    pub cache_surprises: u64,
}

/// The window's numbers: all turns, and split by the mode they ran under.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompactStats {
    /// The window, in days.
    pub days: u32,
    /// Every turn in the window.
    pub all: TurnStats,
    /// Turns scored in shadow mode: the "before".
    pub shadow: TurnStats,
    /// Turns run in active mode: the "after".
    pub active: TurnStats,
}

/// The numbers for `turns` (any order).
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "token sums stay far below 2^52; means need no more precision"
)]
pub fn summarize<'a>(turns: impl IntoIterator<Item = &'a TurnRecord>) -> TurnStats {
    let mut s = TurnStats::default();
    let (mut prompt, mut read, mut output, mut calls, mut context, mut saved) =
        (0_u64, 0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    for t in turns {
        s.turns += 1;
        prompt += t.prompt_tokens();
        read += t.cache_read_tokens;
        output += t.output_tokens;
        calls += u64::from(t.api_calls);
        context += t.context_tokens;
        s.agent_compactions += u64::from(t.compacted);
        s.fresh_sessions += u64::from(t.fresh_session);
        if t.receipt.as_ref().is_some_and(|r| r.acted) {
            s.acted += 1;
        }
        if let Some(decision) = &t.decision {
            s.scored += 1;
            if decision == "fire" {
                s.fired += 1;
                s.predicted_saving_usd += t.net_saving_usd.unwrap_or(0.0);
                saved += t.tokens_saved_per_turn.unwrap_or(0);
                let surprise = t.receipt.as_ref().is_some_and(|r| {
                    r.facts
                        .iter()
                        .any(|f| f.key == "cache_surprise" && f.value == "true")
                });
                s.cache_surprises += u64::from(surprise);
            }
        }
    }
    if s.turns > 0 {
        let n = s.turns as f64;
        s.prompt_tokens_per_turn = prompt as f64 / n;
        s.output_tokens_per_turn = output as f64 / n;
        s.calls_per_turn = calls as f64 / n;
        s.context_tokens_per_turn = context as f64 / n;
        s.predicted_tokens_saved_per_turn = saved as f64 / n;
    }
    if prompt > 0 {
        s.cache_hit_rate = read as f64 / prompt as f64;
    }
    s
}

/// The window's numbers for `turns`.
#[must_use]
pub fn compact_stats(days: u32, turns: &[TurnRecord]) -> CompactStats {
    CompactStats {
        days,
        all: summarize(turns),
        shadow: summarize(turns.iter().filter(|t| t.mode == "shadow")),
        active: summarize(turns.iter().filter(|t| t.mode == "active")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(mode: &str, read: u64, write: u64, decision: Option<(&str, f64)>) -> TurnRecord {
        TurnRecord {
            id: 1,
            room_id: 1,
            session_id: Some("s".to_owned()),
            turn_index: 1,
            message_id: None,
            at_secs: 0,
            mode: mode.to_owned(),
            model: None,
            input_tokens: 0,
            cache_read_tokens: read,
            cache_write_tokens: write,
            cache_write_1h_tokens: 0,
            output_tokens: 100,
            api_calls: 2,
            context_tokens: read + write,
            tool_outputs: Vec::new(),
            compacted: false,
            fresh_session: false,
            decision: decision.map(|(d, _)| d.to_owned()),
            action: None,
            net_saving_usd: decision.map(|(_, usd)| usd),
            tokens_saved_per_turn: decision.map(|_| 1_000),
            receipt: None,
        }
    }

    #[test]
    fn tokens_per_turn_and_hit_rate_split_before_and_after() {
        let turns = [
            record("shadow", 90_000, 10_000, Some(("fire", 0.25))),
            record("shadow", 0, 100_000, Some(("hold", -0.1))),
            record("active", 27_000, 3_000, None),
        ];
        let s = compact_stats(7, &turns);
        assert_eq!(s.all.turns, 3);
        assert_eq!(s.shadow.turns, 2);
        assert!((s.shadow.prompt_tokens_per_turn - 100_000.0).abs() < 1e-9);
        assert!((s.shadow.cache_hit_rate - 0.45).abs() < 1e-9);
        assert_eq!(s.shadow.fired, 1);
        assert!((s.shadow.predicted_saving_usd - 0.25).abs() < 1e-9);
        assert!((s.shadow.predicted_tokens_saved_per_turn - 500.0).abs() < 1e-9);
        assert!((s.active.cache_hit_rate - 0.9).abs() < 1e-9);
        assert!((s.active.prompt_tokens_per_turn - 30_000.0).abs() < 1e-9);
        assert_eq!(s.active.scored, 0);
    }

    #[test]
    fn an_empty_window_is_all_zero() {
        let s = compact_stats(7, &[]);
        assert_eq!(s.all, TurnStats::default());
    }
}
