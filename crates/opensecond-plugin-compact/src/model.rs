//! The math, zero-I/O: what observation masking would reclaim from a session's live context,
//! what each way of going on would cost over the turns left, and whether the predicted net
//! saving says to act.
//!
//! At each turn's start, OpenSecond scores whether to resume the agent's transcript or start a
//! fresh session from a structured checkpoint compiled directly from raw room history with
//! [`opensecond_compact`]:
//!
//! - **resume**: the warm prefix as it is (cache reads while the cache lives);
//! - **mask**: the same transcript with tool results older than the observation window
//!   replaced by stubs (Stage A, *The Complexity Trap*), paying one rewrite;
//! - **fresh**: a new session holding the base prompt plus a checkpoint, paying one write.
//!
//! [`opensecond_compact::evaluate_trigger`] names the action; the turn *fires* only when that
//! action's predicted net saving over the turns left is positive.

use std::collections::HashSet;

use opensecond_compact::{
    CacheLayer, CachePricing, CheckpointId, CompileCheckpointInput, ContextItem,
    DeterministicExtractiveSummarizer, DiskPointer, ItemId, ItemKind, MaskPolicy, ScopeId,
    ScoringConfig, SessionCacheMetrics, SessionId, TaskId, Timestamp, TriggerAction, TriggerConfig,
    compare_cache_strategies, compile_checkpoint_with_summarizer, evaluate_trigger, run_stage_a,
    select_under_budget,
};
use opensecond_core::RoomId;
use opensecond_plugin_sdk::TurnMessageSummary;
use serde::{Deserialize, Serialize};

/// Base prompt (system prompt and tools) assumed before any fresh session was seen.
pub const DEFAULT_BASE_TOKENS: u64 = 20_000;

/// Context growth per turn assumed before a session shows its own.
pub const DEFAULT_NEW_TOKENS_PER_TURN: u32 = 2_000;

/// Minimum shadow observation span (days) required before `active` mode opens by default.
pub const SHADOW_GATE_MIN_DAYS: f64 = 7.0;

/// Minimum scored shadow turns required before `active` mode opens by default.
pub const SHADOW_GATE_MIN_SCORED_TURNS: u64 = 20;

/// Maximum cache-prediction surprise rate allowed for the shadow gate to pass.
pub const SHADOW_GATE_MAX_CACHE_SURPRISE_RATE: f64 = 0.15;

/// How the plugin acts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompactMode {
    /// Keeps nothing, scores nothing.
    Off,
    /// Scores every turn and keeps the receipt; changes nothing.
    #[default]
    Shadow,
    /// Acts on a firing `cold_reset_checkpoint` turn by starting a fresh session from a compiled
    /// checkpoint.
    Active,
}

impl CompactMode {
    /// The wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Shadow => "shadow",
            Self::Active => "active",
        }
    }
}

/// The plugin's settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct CompactSettings {
    /// Off, shadow (default) or active.
    pub mode: CompactMode,
    /// Tool results older than this many turns are maskable.
    pub observation_window_turns: u32,
    /// Tool results smaller than this are never masked.
    pub min_mask_tokens: u32,
    /// The checkpoint a fresh session starts from, in tokens.
    pub checkpoint_tokens: u32,
    /// Turns assumed left in a session before the room shows its own session lengths.
    pub default_remaining_turns: u32,
    /// Context size past which bunyan names a cold reset whatever the cost (context rot).
    pub hard_token_limit: u32,
    /// The least predicted saving (USD at API prices) that counts as positive.
    pub min_net_saving_usd: f64,
}

impl Default for CompactSettings {
    fn default() -> Self {
        let mask = MaskPolicy::default();
        Self {
            mode: CompactMode::default(),
            observation_window_turns: mask.observation_window_turns,
            min_mask_tokens: mask.min_mask_tokens,
            checkpoint_tokens: 8_000,
            default_remaining_turns: 6,
            hard_token_limit: TriggerConfig::default().hard_token_limit,
            min_net_saving_usd: 0.0,
        }
    }
}

/// Readiness of the 1-week shadow gate before enabling `active` mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ShadowGateStatus {
    /// `true` once the 1-week, minimum-sample, and cache-accuracy checks all pass.
    pub ready: bool,
    /// Span between oldest and newest shadow turn in days.
    pub days_observed: f64,
    /// Minimum days required (`7`).
    pub required_days: u32,
    /// Scored shadow turns observed.
    pub scored_turns: u64,
    /// Minimum scored shadow turns required (`20`).
    pub min_scored_turns: u64,
    /// Share of scored shadow turns whose cache warmth differed from prediction.
    pub cache_surprise_rate: f64,
    /// Maximum allowed cache surprise rate (`0.15`).
    pub max_cache_surprise_rate: f64,
    /// Reasons the gate has not passed yet (empty when [`Self::ready`] is `true`).
    pub reasons: Vec<String>,
}

/// Minimal view of one shadow turn used to evaluate [`evaluate_shadow_gate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowSample {
    /// When the turn completed (epoch seconds).
    pub at_secs: i64,
    /// Whether the turn was scored.
    pub scored: bool,
    /// Whether the cache behaved differently from prediction.
    pub cache_surprise: bool,
}

/// Evaluates whether the 1-week shadow gate allows switching to `active` mode.
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "epoch spans and sample counts stay far below 2^52"
)]
pub fn evaluate_shadow_gate(samples: &[ShadowSample]) -> ShadowGateStatus {
    let mut min_at = i64::MAX;
    let mut max_at = i64::MIN;
    let mut scored_turns = 0_u64;
    let mut surprises = 0_u64;
    for sample in samples {
        min_at = min_at.min(sample.at_secs);
        max_at = max_at.max(sample.at_secs);
        if sample.scored {
            scored_turns += 1;
            if sample.cache_surprise {
                surprises += 1;
            }
        }
    }
    let days_observed = if samples.len() >= 2 && max_at > min_at {
        (max_at - min_at) as f64 / 86_400.0
    } else {
        0.0
    };
    let cache_surprise_rate = if scored_turns > 0 {
        surprises as f64 / scored_turns as f64
    } else {
        0.0
    };
    let mut reasons = Vec::new();
    if days_observed < SHADOW_GATE_MIN_DAYS {
        reasons.push(format!(
            "observed {days_observed:.1} days of shadow data (need at least {SHADOW_GATE_MIN_DAYS:.0} days)"
        ));
    }
    if scored_turns < SHADOW_GATE_MIN_SCORED_TURNS {
        reasons.push(format!(
            "scored {scored_turns} shadow turns (need at least {SHADOW_GATE_MIN_SCORED_TURNS})"
        ));
    }
    if scored_turns > 0 && cache_surprise_rate > SHADOW_GATE_MAX_CACHE_SURPRISE_RATE {
        reasons.push(format!(
            "cache surprise rate {:.1}% exceeds {:.0}%",
            cache_surprise_rate * 100.0,
            SHADOW_GATE_MAX_CACHE_SURPRISE_RATE * 100.0
        ));
    }
    ShadowGateStatus {
        ready: reasons.is_empty(),
        days_observed,
        required_days: 7,
        scored_turns,
        min_scored_turns: SHADOW_GATE_MIN_SCORED_TURNS,
        cache_surprise_rate,
        max_cache_surprise_rate: SHADOW_GATE_MAX_CACHE_SURPRISE_RATE,
        reasons,
    }
}

/// One earlier turn of the session, as kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerTurn {
    /// Its place in the session (1 = the first).
    pub turn_index: u32,
    /// When it ended (epoch seconds).
    pub at_secs: i64,
    /// Context occupied after its last model call.
    pub context_tokens: u64,
    /// Estimated tokens of each tool result it read.
    pub tool_outputs: Vec<u32>,
    /// The agent compacted its own transcript during it.
    pub compacted: bool,
    /// Its cache writes were mostly one-hour ones.
    pub one_hour_cache: bool,
}

/// What a turn's start is scored on.
#[derive(Clone, Debug)]
pub struct AssessInput<'a> {
    /// The room being scored.
    pub room: RoomId,
    /// The active session identifier, when known.
    pub session_id: Option<&'a str>,
    /// The session's earlier turns, oldest first.
    pub ledger: &'a [LedgerTurn],
    /// Recent room transcript messages, chronological.
    pub transcript: &'a [TurnMessageSummary],
    /// Now (epoch seconds): the turn's start.
    pub now_secs: i64,
    /// The model, when known (for prices).
    pub model: Option<&'a str>,
    /// The base prompt a fresh session starts with.
    pub base_tokens: u64,
    /// Turns expected to follow in this session, this one included.
    pub remaining_turns: u32,
    /// The settings.
    pub settings: &'a CompactSettings,
}

/// The receipt of one scored turn start.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Assessment {
    /// What bunyan's trigger named: `resume_warm`, `mask_in_place`, `cold_reset_checkpoint`.
    pub action: TriggerAction,
    /// The named action's predicted net saving is positive: it would act.
    pub fire: bool,
    /// Why bunyan named it.
    pub reasons: Vec<String>,
    /// Context the session holds now.
    pub current_tokens: u64,
    /// What a fresh session from a checkpoint would hold.
    pub fresh_tokens: u64,
    /// Tokens masking would reclaim.
    pub maskable_tokens: u64,
    /// Tool results masking would stub out.
    pub masked_count: u32,
    /// Context items constructed from transcript + tool observations for Stage A.
    pub transcript_items: u32,
    /// Seconds since the session's last turn ended.
    pub idle_secs: u64,
    /// The prompt cache is still alive.
    pub cache_warm: bool,
    /// The cache lifetime the session writes with (seconds).
    pub cache_ttl_secs: u64,
    /// Turns after which a fresh start pays for itself.
    pub break_even_turns: f64,
    /// Turns expected to follow.
    pub remaining_turns: u32,
    /// Context growth per turn.
    pub new_tokens_per_turn: u32,
    /// Predicted cost of resuming over the turns left (USD at API prices).
    pub resume_usd: f64,
    /// Predicted cost of masking in place.
    pub mask_usd: f64,
    /// Predicted cost of a fresh start from a checkpoint.
    pub fresh_usd: f64,
    /// The named action's predicted saving against resuming (negative: it costs more).
    pub net_saving_usd: f64,
    /// Context tokens the named action would not resend each turn.
    pub tokens_saved_per_turn: u64,
}

/// The session's live context: its turns since the agent last compacted it.
#[must_use]
pub fn live_turns(ledger: &[LedgerTurn]) -> &[LedgerTurn] {
    ledger
        .iter()
        .rposition(|turn| turn.compacted)
        .map_or(ledger, |last| &ledger[last + 1..])
}

/// List prices for `model`: input per million tokens and the cache read multiplier, with the
/// write multiplier and lifetime of the cache the session writes with.
#[must_use]
pub fn pricing_for(model: Option<&str>, one_hour_cache: bool) -> CachePricing {
    let name = model.unwrap_or_default().to_ascii_lowercase();
    let current = name.contains("5-5") || name.contains("5.5") || name.contains("5-2");
    let (input, read) = if name.contains("fable") || name.contains("mythos") {
        (if name.contains("5-2") { 8.0 } else { 10.0 }, 0.025)
    } else if name.contains("sonnet") {
        if current { (2.0, 0.05) } else { (3.0, 0.1) }
    } else if name.contains("haiku") {
        if current { (0.10, 0.1) } else { (1.0, 0.1) }
    } else if name.contains("opus") && !current {
        (5.0, 0.1)
    } else {
        (4.0, 0.05)
    };
    CachePricing {
        input_cost_per_million: input,
        cache_write_multiplier: if one_hour_cache { 2.0 } else { 1.25 },
        cache_read_multiplier: read,
        cache_ttl_secs: if one_hour_cache { 3_600 } else { 300 },
    }
}

/// Builds deterministic [`ContextItem`] entries from the room's transcript messages and the live
/// session's recorded tool observations.
#[must_use]
pub fn build_context_items(
    room: RoomId,
    session_id: Option<&str>,
    ledger: &[LedgerTurn],
    live: &[LedgerTurn],
    transcript: &[TurnMessageSummary],
) -> Vec<ContextItem> {
    let scope = format!("room:{}", room.get());
    let session = session_id.unwrap_or("session");
    let after_compaction_secs = ledger
        .iter()
        .rposition(|turn| turn.compacted)
        .map(|idx| ledger[idx].at_secs);
    let first_live_turn = live.first().map_or(1, |t| t.turn_index);
    let last_live_turn = live.last().map_or(first_live_turn, |t| t.turn_index);

    let mut items = Vec::with_capacity(transcript.len() + live.len() * 2);
    for msg in transcript {
        let msg_secs = msg.created_at.as_second();
        if after_compaction_secs.is_some_and(|cut| msg_secs <= cut) {
            continue;
        }
        if msg.text.trim().is_empty() {
            continue;
        }
        let turn_index = live
            .iter()
            .find(|t| t.at_secs >= msg_secs)
            .map_or(last_live_turn, |t| t.turn_index);
        let (kind, layer) = match msg.author.as_str() {
            "assistant" => (ItemKind::AssistantTurn, CacheLayer::Working),
            "event" => (ItemKind::UserTurn, CacheLayer::WakePacket),
            _ => (ItemKind::UserTurn, CacheLayer::Working),
        };
        items.push(
            ContextItem::new(
                format!("m-{}", msg.id.get()),
                scope.as_str(),
                session,
                kind,
                msg.text.clone(),
                turn_index,
                Timestamp::from_unix_secs(msg_secs),
            )
            .with_layer(layer),
        );
    }
    for turn in live {
        for (n, &tokens) in turn.tool_outputs.iter().enumerate() {
            items.push(
                ContextItem::new(
                    format!("t{}-{n}", turn.turn_index),
                    scope.as_str(),
                    session,
                    ItemKind::ToolOutput,
                    format!(
                        "[tool output #{} from turn {} ({tokens} tokens)]",
                        n + 1,
                        turn.turn_index
                    ),
                    turn.turn_index,
                    Timestamp::from_unix_secs(turn.at_secs),
                )
                .with_tokens(tokens),
            );
        }
    }
    items
}

/// Scores a turn's start: resume, mask or fresh, and whether it would act.
#[must_use]
pub fn assess(input: &AssessInput<'_>) -> Option<Assessment> {
    let live = live_turns(input.ledger);
    let last = live.last()?;
    let settings = input.settings;
    let current_turn = last.turn_index.saturating_add(1);
    let current = last.context_tokens;

    let items = build_context_items(
        input.room,
        input.session_id,
        input.ledger,
        live,
        input.transcript,
    );
    let transcript_items = u32::try_from(items.len()).unwrap_or(u32::MAX);
    let masking = run_stage_a(
        &items,
        current_turn,
        &MaskPolicy {
            observation_window_turns: settings.observation_window_turns,
            min_mask_tokens: settings.min_mask_tokens,
            fixed_stub_tokens: None,
            prune_epistemic: true,
        },
    );
    let maskable = u64::from(masking.tokens_saved_by_masking).min(current);
    let fresh = input
        .base_tokens
        .saturating_add(u64::from(settings.checkpoint_tokens))
        .min(current);
    let idle_secs = u64::try_from(input.now_secs.saturating_sub(last.at_secs)).unwrap_or(0);
    let pricing = pricing_for(input.model, last.one_hour_cache);
    let new_per_turn = new_tokens_per_turn(live);
    let remaining = input.remaining_turns.max(1);

    let metrics = SessionCacheMetrics {
        current_tokens: clamp_u32(current),
        projected_compact_tokens: clamp_u32(fresh),
        remaining_turns: remaining,
        avg_new_tokens_per_turn: new_per_turn,
        wake_packet_tokens: 0,
        idle_secs,
        maskable_tokens: clamp_u32(maskable),
        epistemic_dirty_tokens: 0,
    };
    let trigger = evaluate_trigger(
        &metrics,
        &pricing,
        &TriggerConfig {
            hard_token_limit: settings.hard_token_limit,
            ..TriggerConfig::default()
        },
    );
    let mask_cost = compare_cache_strategies(
        clamp_u32(current),
        clamp_u32(current.saturating_sub(maskable)),
        remaining,
        new_per_turn,
        0,
        idle_secs,
        &pricing,
    )
    .cold_reset
    .total_cost_usd;
    let resume_usd = trigger.cost_comparison.stratified_warm.total_cost_usd;
    let fresh_usd = trigger.cost_comparison.cold_reset.total_cost_usd;

    let (net_saving_usd, tokens_saved_per_turn) = match trigger.action {
        TriggerAction::ColdResetCheckpoint => (resume_usd - fresh_usd, current - fresh),
        TriggerAction::MaskInPlace => (resume_usd - mask_cost, maskable),
        TriggerAction::ResumeWarm => (0.0, 0),
    };
    let fire = trigger.action != TriggerAction::ResumeWarm
        && net_saving_usd > settings.min_net_saving_usd.max(0.0);

    Some(Assessment {
        action: trigger.action,
        fire,
        reasons: trigger.reasons,
        current_tokens: current,
        fresh_tokens: fresh,
        maskable_tokens: maskable,
        masked_count: u32::try_from(masking.masked_records.len()).unwrap_or(u32::MAX),
        transcript_items,
        idle_secs,
        cache_warm: trigger.cache_warm,
        cache_ttl_secs: pricing.cache_ttl_secs,
        break_even_turns: trigger.break_even_turns,
        remaining_turns: remaining,
        new_tokens_per_turn: new_per_turn,
        resume_usd,
        mask_usd: mask_cost,
        fresh_usd,
        net_saving_usd,
        tokens_saved_per_turn,
    })
}

/// Compiles a zero-drift structured Markdown checkpoint from the room's transcript and live turns
/// using Stage A masking, Stage B budgeted knapsack selection, and [`DeterministicExtractiveSummarizer`].
#[must_use]
pub fn compile_session_checkpoint(
    input: &AssessInput<'_>,
    active_task_id: Option<i64>,
) -> Option<String> {
    let live = live_turns(input.ledger);
    let last = live.last()?;
    let current_turn = last.turn_index.saturating_add(1);
    let settings = input.settings;
    let scope_id = ScopeId::new(format!("room:{}", input.room.get()));
    let session_id = SessionId::new(input.session_id.unwrap_or("session"));

    let mut items = build_context_items(
        input.room,
        input.session_id,
        input.ledger,
        live,
        input.transcript,
    );
    if items.is_empty() {
        items.push(ContextItem::new(
            "session-state",
            scope_id.clone(),
            session_id.clone(),
            ItemKind::TaskState,
            format!(
                "Fresh checkpoint started at turn {} ({} tokens before reset).",
                current_turn, last.context_tokens
            ),
            last.turn_index,
            Timestamp::from_unix_secs(input.now_secs),
        ));
    }

    let stage_a = run_stage_a(
        &items,
        current_turn,
        &MaskPolicy {
            observation_window_turns: settings.observation_window_turns,
            min_mask_tokens: settings.min_mask_tokens,
            fixed_stub_tokens: None,
            prune_epistemic: true,
        },
    );
    let active_tasks: Vec<TaskId> =
        active_task_id.map_or_default(|id| vec![TaskId::new(format!("T-{id}"))]);
    let keep_budget = settings.checkpoint_tokens.max(500);
    let last_k = settings.observation_window_turns.clamp(1, 6);
    let selection = select_under_budget(
        &stage_a.surviving,
        current_turn,
        &active_tasks,
        keep_budget,
        last_k,
        &ScoringConfig::default(),
    );

    let mut evicted_pointers: Vec<DiskPointer> = stage_a
        .masked_records
        .iter()
        .map(|m| m.pointer.clone())
        .chain(stage_a.pruned_epistemic.iter().map(|p| p.pointer.clone()))
        .chain(selection.evicted.iter().map(|e| e.pointer.clone()))
        .collect();
    let evicted_ids: HashSet<&ItemId> = selection.evicted.iter().map(|e| &e.item_id).collect();
    let raw_evicted: Vec<ContextItem> = stage_a
        .surviving
        .iter()
        .filter(|item| {
            evicted_ids.contains(&item.id)
                && item.summary_generation == 0
                && item.kind != ItemKind::Summary
        })
        .cloned()
        .collect();
    let max_summary_tokens = (keep_budget / 4).clamp(128, 1_500);
    let checkpoint_input = CompileCheckpointInput {
        id: CheckpointId::new(format!("ckpt-{}-{current_turn}", input.room.get())),
        scope: scope_id,
        session_id,
        created_at: Timestamp::from_unix_secs(input.now_secs),
        at_turn: current_turn,
        generation: 1,
        selected: &selection.selected,
        evicted_pointers: std::mem::take(&mut evicted_pointers),
        wake_packet: Vec::new(),
    };
    let compiled = compile_checkpoint_with_summarizer(
        checkpoint_input,
        &raw_evicted,
        &DeterministicExtractiveSummarizer,
        max_summary_tokens,
        &active_tasks,
    )
    .ok()?;
    let markdown = compiled.render_markdown();
    (!markdown.trim().is_empty()).then_some(markdown)
}

/// Turns expected to follow in a session at `current_turn`, from the room's finished session
/// lengths (their mean), or the settings' default without any.
#[must_use]
pub fn remaining_turns(session_lengths: &[u32], current_turn: u32, default: u32) -> u32 {
    if session_lengths.is_empty() {
        return default.max(1);
    }
    let total: u64 = session_lengths.iter().map(|&n| u64::from(n)).sum();
    let count = u64::try_from(session_lengths.len()).unwrap_or(u64::MAX);
    let mean = u32::try_from(total.div_ceil(count)).unwrap_or(u32::MAX);
    mean.saturating_sub(current_turn).max(1)
}

/// Mean growth of the live context per turn, or the default before two turns are seen.
fn new_tokens_per_turn(live: &[LedgerTurn]) -> u32 {
    let growth: Vec<u64> = live
        .windows(2)
        .map(|pair| {
            pair[1]
                .context_tokens
                .saturating_sub(pair[0].context_tokens)
        })
        .collect();
    if growth.is_empty() {
        return DEFAULT_NEW_TOKENS_PER_TURN;
    }
    let count = u64::try_from(growth.len()).unwrap_or(u64::MAX);
    clamp_u32(growth.iter().sum::<u64>() / count)
}

fn clamp_u32(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use opensecond_core::MessageId;

    use super::*;

    fn turn(index: u32, at: i64, context: u64, tools: &[u32]) -> LedgerTurn {
        LedgerTurn {
            turn_index: index,
            at_secs: at,
            context_tokens: context,
            tool_outputs: tools.to_vec(),
            compacted: false,
            one_hour_cache: false,
        }
    }

    fn input<'a>(
        ledger: &'a [LedgerTurn],
        now: i64,
        remaining: u32,
        settings: &'a CompactSettings,
    ) -> AssessInput<'a> {
        AssessInput {
            room: RoomId::new(1),
            session_id: Some("sess-1"),
            ledger,
            transcript: &[],
            now_secs: now,
            model: Some("claude-opus-5-5"),
            base_tokens: 20_000,
            remaining_turns: remaining,
            settings,
        }
    }

    #[test]
    fn a_session_without_turns_is_not_scored() {
        let settings = CompactSettings::default();
        assert!(assess(&input(&[], 0, 5, &settings)).is_none());
    }

    #[test]
    fn a_small_warm_session_resumes_and_does_not_fire() {
        let settings = CompactSettings::default();
        let ledger = [
            turn(1, 1_000, 22_000, &[300]),
            turn(2, 1_060, 25_000, &[400]),
        ];
        let a = assess(&input(&ledger, 1_120, 3, &settings)).unwrap();
        assert_eq!(a.action, TriggerAction::ResumeWarm);
        assert!(!a.fire);
        assert!(a.cache_warm);
        assert_eq!(a.maskable_tokens, 0);
        assert_eq!(a.new_tokens_per_turn, 3_000);
    }

    #[test]
    fn old_large_tool_results_are_maskable_and_recent_ones_are_not() {
        let settings = CompactSettings::default();
        let mut ledger: Vec<LedgerTurn> = (1..=14)
            .map(|i| {
                turn(
                    i,
                    1_000 + i64::from(i) * 30,
                    30_000 + u64::from(i) * 3_000,
                    &[],
                )
            })
            .collect();
        ledger[0].tool_outputs = vec![2_500, 150];
        ledger[1].tool_outputs = vec![1_800];
        ledger[12].tool_outputs = vec![5_000];
        let a = assess(&input(&ledger, 1_500, 10, &settings)).unwrap();
        assert_eq!(
            a.masked_count, 2,
            "turn 13's result is inside the window, 150 is too small"
        );
        assert!(a.maskable_tokens > 4_000 && a.maskable_tokens < 4_300);
    }

    #[test]
    fn a_large_context_after_the_cache_expired_fires_a_fresh_start() {
        let settings = CompactSettings::default();
        let ledger = [turn(1, 1_000, 150_000, &[]), turn(2, 1_100, 180_000, &[])];
        let a = assess(&input(&ledger, 1_100 + 3_600, 8, &settings)).unwrap();
        assert!(!a.cache_warm);
        assert_eq!(a.action, TriggerAction::ColdResetCheckpoint);
        assert!(a.fire);
        assert!(a.net_saving_usd > 0.0);
        assert_eq!(a.fresh_tokens, 28_000);
        assert_eq!(a.tokens_saved_per_turn, 152_000);
        assert!(a.fresh_usd < a.resume_usd);
    }

    #[test]
    fn the_hard_limit_names_a_reset_but_only_a_positive_saving_fires_it() {
        let settings = CompactSettings {
            hard_token_limit: 50_000,
            ..CompactSettings::default()
        };
        let ledger = [turn(1, 1_000, 60_000, &[])];
        // One warm turn left: a fresh start's write costs more than one more warm read.
        let a = assess(&input(&ledger, 1_010, 1, &settings)).unwrap();
        assert_eq!(a.action, TriggerAction::ColdResetCheckpoint);
        assert!(a.net_saving_usd < 0.0);
        assert!(!a.fire);
    }

    #[test]
    fn the_live_context_starts_after_the_agents_own_compaction() {
        let mut ledger = vec![
            turn(1, 0, 10, &[9_000]),
            turn(2, 0, 10, &[9_000]),
            turn(3, 0, 10, &[]),
            turn(4, 0, 10, &[]),
        ];
        ledger[1].compacted = true;
        let live = live_turns(&ledger);
        assert_eq!(live.len(), 2);
        assert_eq!(live[0].turn_index, 3);
    }

    #[test]
    fn one_hour_cache_doubles_writes_and_lives_an_hour() {
        let p = pricing_for(Some("claude-opus-5-5"), true);
        assert!((p.cache_write_multiplier - 2.0).abs() < f64::EPSILON);
        assert_eq!(p.cache_ttl_secs, 3_600);
        let f = pricing_for(Some("claude-fable-5-2"), false);
        assert!((f.input_cost_per_million - 8.0).abs() < f64::EPSILON);
        assert!((f.cache_read_multiplier - 0.025).abs() < f64::EPSILON);
        let s = pricing_for(Some("claude-sonnet-5-5"), false);
        assert!((s.input_cost_per_million - 2.0).abs() < f64::EPSILON);
    }

    #[test]
    fn remaining_turns_come_from_the_rooms_session_lengths() {
        assert_eq!(remaining_turns(&[], 3, 6), 6);
        assert_eq!(remaining_turns(&[10, 20], 4, 6), 11);
        assert_eq!(remaining_turns(&[2], 9, 6), 1);
    }

    #[test]
    fn transcript_items_and_checkpoint_compilation_preserve_recent_turns_and_pointers() {
        let settings = CompactSettings {
            checkpoint_tokens: 500,
            ..CompactSettings::default()
        };
        let ledger = [
            turn(1, 1_000, 140_000, &[5_000]),
            turn(2, 1_100, 180_000, &[1_200]),
        ];
        let transcript = vec![
            TurnMessageSummary {
                id: MessageId::new(10),
                room: RoomId::new(1),
                author: "owner".to_owned(),
                text: "Audit the database schema and migration order.".to_owned(),
                created_at: jiff::Timestamp::from_second(990).unwrap(),
            },
            TurnMessageSummary {
                id: MessageId::new(11),
                room: RoomId::new(1),
                author: "assistant".to_owned(),
                text: "Verified migrations end at m20261210_000002_lab_labels.".to_owned(),
                created_at: jiff::Timestamp::from_second(1_000).unwrap(),
            },
            TurnMessageSummary {
                id: MessageId::new(12),
                room: RoomId::new(1),
                author: "event".to_owned(),
                text: "Event: scheduled check-in".to_owned(),
                created_at: jiff::Timestamp::from_second(1_090).unwrap(),
            },
        ];
        let mut inp = input(&ledger, 4_800, 8, &settings);
        inp.transcript = &transcript;
        let a = assess(&inp).unwrap();
        assert_eq!(a.transcript_items, 5);
        let md = compile_session_checkpoint(&inp, Some(5438)).expect("compiled checkpoint");
        assert!(md.contains("Session Checkpoint `ckpt-1-3`"));
        assert!(md.contains("Audit the database schema"));
    }

    #[test]
    fn shadow_gate_requires_one_week_and_minimum_scored_turns() {
        let short: Vec<ShadowSample> = (0..25)
            .map(|i| ShadowSample {
                at_secs: 1_800_000_000 + i * 60,
                scored: true,
                cache_surprise: false,
            })
            .collect();
        let gate_short = evaluate_shadow_gate(&short);
        assert!(!gate_short.ready);
        assert!(gate_short.reasons.iter().any(|r| r.contains("7 days")));

        let mut week: Vec<ShadowSample> = (0..20)
            .map(|i| ShadowSample {
                at_secs: 1_800_000_000 + i * 33_000,
                scored: true,
                cache_surprise: false,
            })
            .collect();
        week.push(ShadowSample {
            at_secs: 1_800_000_000 + 7 * 86_400 + 60,
            scored: true,
            cache_surprise: false,
        });
        let gate_ready = evaluate_shadow_gate(&week);
        assert!(gate_ready.ready, "{gate_ready:?}");
        assert_eq!(gate_ready.reasons, Vec::<String>::new());
    }
}
