//! The receipt kept with each scored turn: the numbers and facts behind its decision, in the
//! shape Developer Mode's Lab lists (`compact:<room>:<message>` under the Compact stage). No
//! message text is ever kept.

use opensecond_compact::TriggerAction;
use opensecond_core::room_context::TurnUsage;
use serde::{Deserialize, Serialize};

use crate::model::{Assessment, CompactMode};

/// One named number, with the cutoff it was compared to, if any.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptNumber {
    /// Its key.
    pub key: String,
    /// Its value.
    pub value: f64,
    /// The cutoff it was compared to, if one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
}

/// One named fact.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptFact {
    /// Its key.
    pub key: String,
    /// Its value.
    pub value: String,
}

/// A scored turn's receipt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompactReceipt {
    /// `fire` (the named action pays) or `hold`.
    pub decision: String,
    /// Whether this plugin actually started a fresh session from a checkpoint (`active` mode only).
    pub acted: bool,
    /// One line on what it found.
    pub summary: String,
    /// Worth a look: it fired, or the cache did not do what it predicted.
    pub anomaly: bool,
    /// The numbers, in reading order.
    pub numbers: Vec<ReceiptNumber>,
    /// The facts.
    pub facts: Vec<ReceiptFact>,
}

/// The wire name of a trigger action.
#[must_use]
pub const fn action_name(action: TriggerAction) -> &'static str {
    match action {
        TriggerAction::ResumeWarm => "resume_warm",
        TriggerAction::MaskInPlace => "mask_in_place",
        TriggerAction::ColdResetCheckpoint => "cold_reset_checkpoint",
    }
}

/// The receipt for a turn scored as `assessment` at its start, which then ran as `usage`.
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "token counts stay far below 2^52; the Lab shows them as numbers"
)]
pub fn build(
    assessment: &Assessment,
    usage: &TurnUsage,
    mode: CompactMode,
    acted: bool,
) -> CompactReceipt {
    let a = assessment;
    let decision = if a.fire { "fire" } else { "hold" };
    let tokens_after = match a.action {
        TriggerAction::ColdResetCheckpoint => a.fresh_tokens,
        TriggerAction::MaskInPlace => a.current_tokens.saturating_sub(a.maskable_tokens),
        TriggerAction::ResumeWarm => a.current_tokens,
    };
    let hit_rate = usage.cache_hit_rate();
    // Predicted warm but the turn read nothing from the cache (or the other way round): the
    // cache model is off for this room, which is what the Lab should show first.
    let cache_surprise = usage.prompt_tokens() > 0
        && !usage.fresh_session
        && (a.cache_warm == (usage.cache_read_tokens == 0));
    let n = |key: &str, value: f64, threshold: Option<f64>| ReceiptNumber {
        key: key.to_owned(),
        value,
        threshold,
    };
    let numbers = vec![
        n("tokens_before", a.current_tokens as f64, None),
        n("tokens_after", tokens_after as f64, None),
        n("tokens_saved_by_masking", a.maskable_tokens as f64, None),
        n("tokens_saved_by_epistemic_pruning", 0.0, None),
        n("masked_count", f64::from(a.masked_count), None),
        n("transcript_items", f64::from(a.transcript_items), None),
        n("fresh_tokens", a.fresh_tokens as f64, None),
        n(
            "idle_secs",
            a.idle_secs as f64,
            Some(a.cache_ttl_secs as f64),
        ),
        n(
            "break_even_turns",
            a.break_even_turns,
            Some(f64::from(a.remaining_turns)),
        ),
        n("remaining_turns", f64::from(a.remaining_turns), None),
        n(
            "new_tokens_per_turn",
            f64::from(a.new_tokens_per_turn),
            None,
        ),
        n("cost_resume_usd", a.resume_usd, None),
        n("cost_mask_usd", a.mask_usd, None),
        n("cost_fresh_usd", a.fresh_usd, None),
        n("net_saving_usd", a.net_saving_usd, Some(0.0)),
        n("actual_prompt_tokens", usage.prompt_tokens() as f64, None),
        n(
            "actual_cache_read_tokens",
            usage.cache_read_tokens as f64,
            None,
        ),
        n(
            "actual_cache_write_tokens",
            usage.cache_write_tokens as f64,
            None,
        ),
        n("actual_output_tokens", usage.output_tokens as f64, None),
        n("actual_cache_hit_rate", hit_rate.unwrap_or(0.0), None),
    ];
    let f = |key: &str, value: String| ReceiptFact {
        key: key.to_owned(),
        value,
    };
    let facts = vec![
        f("trigger", decision.to_owned()),
        f("action", action_name(a.action).to_owned()),
        f("shadow", (mode != CompactMode::Active).to_string()),
        f("acted", acted.to_string()),
        f("cache_warm", a.cache_warm.to_string()),
        f("reasons", a.reasons.join("; ")),
        f("model", usage.model.clone().unwrap_or_default()),
        f("fresh_session", usage.fresh_session.to_string()),
        f("compacted_by_agent", usage.compacted.to_string()),
        f("cache_surprise", cache_surprise.to_string()),
    ];
    CompactReceipt {
        decision: decision.to_owned(),
        acted,
        summary: summary(a, tokens_after, acted),
        anomaly: a.fire || cache_surprise,
        numbers,
        facts,
    }
}

fn summary(a: &Assessment, tokens_after: u64, acted: bool) -> String {
    let k = |t: u64| format!("{}k", t.div_ceil(1_000));
    match (a.action, a.fire, acted) {
        (TriggerAction::ColdResetCheckpoint, true, true) => format!(
            "Started fresh from a checkpoint: {} -> {} tokens, predicted saving ${:.3} over {} turns",
            k(a.current_tokens),
            k(tokens_after),
            a.net_saving_usd,
            a.remaining_turns
        ),
        (TriggerAction::ColdResetCheckpoint, true, false) => format!(
            "Would start fresh from a checkpoint: {} -> {} tokens, saving ${:.3} over {} turns",
            k(a.current_tokens),
            k(tokens_after),
            a.net_saving_usd,
            a.remaining_turns
        ),
        (TriggerAction::MaskInPlace, true, _) => format!(
            "Would mask {} old tool results ({} tokens), saving ${:.3} over {} turns",
            a.masked_count,
            k(a.maskable_tokens),
            a.net_saving_usd,
            a.remaining_turns
        ),
        (TriggerAction::ResumeWarm, _, _) => format!(
            "Resume: {} tokens, {}",
            k(a.current_tokens),
            if a.cache_warm {
                "cache warm"
            } else {
                "cache cold"
            }
        ),
        (action, false, _) => format!(
            "Held: {} would cost ${:.3} more than resuming",
            action_name(action),
            -a.net_saving_usd
        ),
    }
}

#[cfg(test)]
mod tests {
    use opensecond_core::RoomId;

    use super::*;

    fn assessment(action: TriggerAction, fire: bool, warm: bool) -> Assessment {
        Assessment {
            action,
            fire,
            reasons: vec!["r".to_owned()],
            current_tokens: 180_000,
            fresh_tokens: 28_000,
            maskable_tokens: 4_000,
            masked_count: 2,
            transcript_items: 4,
            idle_secs: 4_000,
            cache_warm: warm,
            cache_ttl_secs: 300,
            break_even_turns: 2.0,
            remaining_turns: 8,
            new_tokens_per_turn: 2_000,
            resume_usd: 1.0,
            mask_usd: 0.9,
            fresh_usd: 0.4,
            net_saving_usd: 0.6,
            tokens_saved_per_turn: 152_000,
        }
    }

    fn usage(read: u64) -> TurnUsage {
        TurnUsage {
            room: RoomId::new(1),
            session_id: Some("s".to_owned()),
            at: jiff::Timestamp::UNIX_EPOCH,
            input_tokens: 5,
            cache_read_tokens: read,
            cache_write_tokens: 180_000 - read,
            cache_write_1h_tokens: 0,
            output_tokens: 300,
            api_calls: 1,
            context_tokens: 181_000,
            model: Some("claude-opus-5-5".to_owned()),
            compacted: false,
            fresh_session: false,
            tool_outputs: Vec::new(),
        }
    }

    fn number(receipt: &CompactReceipt, key: &str) -> f64 {
        receipt.numbers.iter().find(|n| n.key == key).unwrap().value
    }

    #[test]
    fn a_firing_fresh_start_is_an_anomaly_with_its_numbers() {
        let a = assessment(TriggerAction::ColdResetCheckpoint, true, false);
        let r = build(&a, &usage(0), CompactMode::Shadow, false);
        assert_eq!(r.decision, "fire");
        assert!(r.anomaly);
        assert!(!r.acted);
        assert!((number(&r, "tokens_after") - 28_000.0).abs() < f64::EPSILON);
        assert!(r.summary.starts_with("Would start fresh"));
        assert!(
            r.facts
                .iter()
                .any(|f| f.key == "shadow" && f.value == "true")
        );
        assert!(
            r.facts
                .iter()
                .any(|f| f.key == "cache_surprise" && f.value == "false")
        );

        let active = build(&a, &usage(0), CompactMode::Active, true);
        assert!(active.acted);
        assert!(
            active
                .summary
                .starts_with("Started fresh from a checkpoint")
        );
        assert!(
            active
                .facts
                .iter()
                .any(|f| f.key == "shadow" && f.value == "false")
        );
    }

    #[test]
    fn a_warm_prediction_with_no_cache_read_is_a_surprise() {
        let a = assessment(TriggerAction::ResumeWarm, false, true);
        let r = build(&a, &usage(0), CompactMode::Shadow, false);
        assert_eq!(r.decision, "hold");
        assert!(r.anomaly);
        assert!(
            r.facts
                .iter()
                .any(|f| f.key == "cache_surprise" && f.value == "true")
        );
        let quiet = build(&a, &usage(170_000), CompactMode::Shadow, false);
        assert!(!quiet.anomaly);
        assert!(number(&quiet, "actual_cache_hit_rate") > 0.9);
    }
}
