//! Scores each turn's start, compiles structured checkpoints when active and beneficial, keeps
//! each finished turn with its receipt, and answers `/api/plugins/compact/*`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use opensecond_compact::TriggerAction;
use opensecond_core::{Clock, MessageId, RoomId};
use opensecond_plugin_sdk::{
    PluginContext, PluginError, PluginHealth, SessionCompactAction, TurnCompletedEvent,
    TurnContextInput, TurnMessageSummary,
};
use serde::{Deserialize, Serialize};

use crate::model::{
    AssessInput, Assessment, CompactMode, CompactSettings, DEFAULT_BASE_TOKENS, ShadowGateStatus,
    assess, compile_session_checkpoint, evaluate_shadow_gate, remaining_turns,
};
use crate::receipt::{self, CompactReceipt};
use crate::stats::{CompactStats, compact_stats};
use crate::store::{CompactStore, NewTurn, Scored, TurnRecord};

/// How many days of turns are kept.
pub const KEEP_DAYS: i64 = 90;

/// The window session lengths are learned from.
const SESSION_LENGTH_DAYS: i64 = 30;

/// Maximum recent transcript messages loaded per turn when building context items.
const TRANSCRIPT_LIMIT: usize = 60;

const DAY_SECS: i64 = 86_400;

/// A turn start's scoring, waiting for the turn to end.
#[derive(Clone, Debug)]
struct Pending {
    message_id: MessageId,
    assessment: Option<Assessment>,
    acted: bool,
}

/// Why a route failed.
#[derive(Debug)]
pub enum CompactOpError {
    /// The request asked for something out of range or blocked by the shadow gate.
    BadRequest(String),
    /// Reading or writing failed.
    Plugin(PluginError),
}

impl From<PluginError> for CompactOpError {
    fn from(err: PluginError) -> Self {
        Self::Plugin(err)
    }
}

/// A partial settings change (absent fields stay).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompactConfigUpdate {
    /// Off, shadow or active.
    pub mode: Option<CompactMode>,
    /// Override the 1-week shadow gate check when enabling `active` mode.
    #[serde(default)]
    pub force_active: Option<bool>,
    /// Tool results older than this many turns are maskable (1-200).
    pub observation_window_turns: Option<u32>,
    /// Tool results smaller than this are never masked.
    pub min_mask_tokens: Option<u32>,
    /// The checkpoint a fresh session starts from, in tokens (500-200,000).
    pub checkpoint_tokens: Option<u32>,
    /// Turns assumed left before the room shows its own (1-1,000).
    pub default_remaining_turns: Option<u32>,
    /// Context size past which a reset is named whatever the cost.
    pub hard_token_limit: Option<u32>,
    /// The least predicted saving that counts as positive (USD, 0 or more).
    pub min_net_saving_usd: Option<f64>,
}

/// One kept turn's receipt, as listed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompactReceiptView {
    /// `compact:<room>:<message>` (or `compact:<room>:row-<id>` without a message).
    pub id: String,
    /// The room.
    pub room_id: i64,
    /// The message that started the turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<i64>,
    /// When the turn ended (epoch seconds).
    pub at: i64,
    /// Its place in the session.
    pub turn_index: u32,
    /// The mode it ran under.
    pub mode: String,
    /// The receipt.
    pub receipt: CompactReceipt,
}

/// The plugin's summary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompactSummary {
    /// The settings.
    pub settings: CompactSettings,
    /// Readiness of the 1-week shadow gate required before `active` mode opens by default.
    pub shadow_gate: ShadowGateStatus,
    /// The last seven days.
    pub week: CompactStats,
}

/// The service behind the hooks and routes.
#[derive(Clone, Debug, Default)]
pub struct CompactService {
    inner: Arc<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    store: OnceLock<CompactStore>,
    context: OnceLock<PluginContext>,
    clock: OnceLock<Arc<dyn Clock>>,
    settings: RwLock<CompactSettings>,
    pending: Mutex<HashMap<RoomId, Pending>>,
    pruned_at: Mutex<i64>,
}

impl CompactService {
    pub(crate) async fn init(&self, ctx: &PluginContext) -> Result<(), PluginError> {
        let store = CompactStore::new(ctx.plugin_store()?.clone());
        let settings = store.settings().await?;
        *self.settings_mut() = settings;
        drop(self.inner.store.set(store));
        drop(self.inner.context.set(ctx.clone()));
        drop(self.inner.clock.set(ctx.clock_arc()));
        Ok(())
    }

    fn store(&self) -> Result<&CompactStore, PluginError> {
        self.inner
            .store
            .get()
            .ok_or_else(|| PluginError::Storage("compact plugin is not initialized".to_owned()))
    }

    fn now_secs(&self) -> i64 {
        self.inner.clock.get().map_or_else(
            || jiff::Timestamp::now().as_second(),
            |c| c.now().as_second(),
        )
    }

    fn settings_mut(&self) -> std::sync::RwLockWriteGuard<'_, CompactSettings> {
        self.inner
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The settings in effect.
    #[must_use]
    pub fn settings(&self) -> CompactSettings {
        self.inner
            .settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Operational health snapshot.
    #[must_use]
    pub fn health(&self) -> PluginHealth {
        if self.inner.store.get().is_none() {
            PluginHealth::degraded("Compact store not initialized yet")
        } else {
            PluginHealth::healthy()
        }
    }

    /// Evaluates the 1-week shadow gate over stored shadow turns.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when reading fails.
    pub async fn shadow_gate(&self) -> Result<ShadowGateStatus, PluginError> {
        let shadow = self.store()?.shadow_turns().await?;
        let samples: Vec<_> = shadow.iter().map(TurnRecord::shadow_sample).collect();
        Ok(evaluate_shadow_gate(&samples))
    }

    /// Applies `update` and keeps the result.
    ///
    /// Transitioning into `active` mode is blocked unless the 1-week shadow gate passes or
    /// `update.force_active == Some(true)`.
    ///
    /// # Errors
    ///
    /// [`CompactOpError::BadRequest`] when a value is out of range or blocked by the shadow gate;
    /// [`CompactOpError::Plugin`] when reading or keeping fails.
    pub async fn update(
        &self,
        update: CompactConfigUpdate,
    ) -> Result<CompactSettings, CompactOpError> {
        let current = self.settings();
        let mut next = current.clone();
        if let Some(mode) = update.mode {
            if mode == CompactMode::Active
                && current.mode != CompactMode::Active
                && update.force_active != Some(true)
            {
                let gate = self.shadow_gate().await?;
                if !gate.ready {
                    return Err(CompactOpError::BadRequest(format!(
                        "1-week shadow gate has not passed yet: {}; keep running in shadow mode or pass forceActive: true to override",
                        gate.reasons.join("; ")
                    )));
                }
            }
            next.mode = mode;
        }
        set_in(
            &mut next.observation_window_turns,
            update.observation_window_turns,
            1..=200,
            "observationWindowTurns",
        )?;
        set_in(
            &mut next.min_mask_tokens,
            update.min_mask_tokens,
            0..=1_000_000,
            "minMaskTokens",
        )?;
        set_in(
            &mut next.checkpoint_tokens,
            update.checkpoint_tokens,
            500..=200_000,
            "checkpointTokens",
        )?;
        set_in(
            &mut next.default_remaining_turns,
            update.default_remaining_turns,
            1..=1_000,
            "defaultRemainingTurns",
        )?;
        set_in(
            &mut next.hard_token_limit,
            update.hard_token_limit,
            1_000..=2_000_000,
            "hardTokenLimit",
        )?;
        if let Some(min) = update.min_net_saving_usd {
            if !min.is_finite() || min < 0.0 {
                return Err(CompactOpError::BadRequest(
                    "minNetSavingUsd must be 0 or more".to_owned(),
                ));
            }
            next.min_net_saving_usd = min;
        }
        self.store()?.save_settings(&next).await?;
        *self.settings_mut() = next.clone();
        Ok(next)
    }

    async fn recent_transcript(&self, room: RoomId) -> Vec<TurnMessageSummary> {
        let Some(ctx) = self.inner.context.get() else {
            return Vec::new();
        };
        let Ok(reader) = ctx.turn_reader() else {
            return Vec::new();
        };
        match reader.recent_messages(room, TRANSCRIPT_LIMIT).await {
            Ok(messages) => messages,
            Err(err) => {
                tracing::warn!(%room, %err, "compact failed reading room transcript; scoring ledger only");
                Vec::new()
            }
        }
    }

    /// Scores the turn about to start and, when `active` and net saving is positive for a cold
    /// reset, compiles an anti-drift checkpoint and requests a fresh session.
    pub(crate) async fn before_turn_compact(
        &self,
        input: &TurnContextInput,
    ) -> Result<SessionCompactAction, PluginError> {
        if input.has_guests_in_room
            || input.readable_scope.is_denied()
            || input.readable_scope.is_guest()
        {
            return Ok(SessionCompactAction::Keep);
        }
        let settings = self.settings();
        if settings.mode == CompactMode::Off {
            return Ok(SessionCompactAction::Keep);
        }
        let store = self.store()?;
        let session = store.latest_session(input.room).await?;
        let Some(last) = session.last() else {
            self.record_pending(input.room, input.message_id, None, false);
            return Ok(SessionCompactAction::Keep);
        };
        let transcript = self.recent_transcript(input.room).await;
        let now = self.now_secs();
        let lengths = store
            .session_lengths(
                input.room,
                now - SESSION_LENGTH_DAYS * DAY_SECS,
                last.session_id.as_deref(),
            )
            .await?;
        let base = store
            .base_tokens(input.room)
            .await?
            .unwrap_or(DEFAULT_BASE_TOKENS);
        let ledger: Vec<_> = session.iter().map(TurnRecord::ledger).collect();
        let assess_input = AssessInput {
            room: input.room,
            session_id: last.session_id.as_deref(),
            ledger: &ledger,
            transcript: &transcript,
            now_secs: now,
            model: last.model.as_deref(),
            base_tokens: base,
            remaining_turns: remaining_turns(
                &lengths,
                last.turn_index.saturating_add(1),
                settings.default_remaining_turns,
            ),
            settings: &settings,
        };
        let assessment = assess(&assess_input);

        let should_reset = settings.mode == CompactMode::Active
            && assessment.as_ref().is_some_and(|a| {
                a.fire
                    && a.action == TriggerAction::ColdResetCheckpoint
                    && a.net_saving_usd > settings.min_net_saving_usd.max(0.0)
            });

        if should_reset
            && let Some(checkpoint) = compile_session_checkpoint(
                &assess_input,
                input.active_task_id.map(opensecond_core::task::TaskId::get),
            )
        {
            self.record_pending(input.room, input.message_id, assessment, true);
            return Ok(SessionCompactAction::FreshSession { checkpoint });
        }

        self.record_pending(input.room, input.message_id, assessment, false);
        Ok(SessionCompactAction::Keep)
    }

    fn record_pending(
        &self,
        room: RoomId,
        message_id: MessageId,
        assessment: Option<Assessment>,
        acted: bool,
    ) {
        self.inner
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                room,
                Pending {
                    message_id,
                    assessment,
                    acted,
                },
            );
    }

    /// Keeps the finished turn, with its receipt when its start was scored.
    pub(crate) async fn after_turn(&self, event: &TurnCompletedEvent) -> Result<(), PluginError> {
        let settings = self.settings();
        if settings.mode == CompactMode::Off {
            return Ok(());
        }
        let pending = self
            .inner
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&event.room)
            .filter(|p| p.message_id == event.prompt_message_id);
        let Some(usage) = &event.usage else {
            return Ok(());
        };
        let store = self.store()?;
        let last = store.last_turn(event.room).await?;
        let turn_index = match last {
            Some(last)
                if !usage.fresh_session
                    && last.session_id.is_some()
                    && last.session_id == usage.session_id =>
            {
                last.turn_index.saturating_add(1)
            }
            _ => 1,
        };
        let acted = pending.as_ref().is_some_and(|p| p.acted);
        let assessment = pending.as_ref().and_then(|p| p.assessment.as_ref());
        let built = assessment.map(|a| (a, receipt::build(a, usage, settings.mode, acted)));
        let scored = built.as_ref().map(|(a, r)| Scored {
            decision: if a.fire { "fire" } else { "hold" },
            action: receipt::action_name(a.action),
            net_saving_usd: a.net_saving_usd,
            tokens_saved_per_turn: if a.fire { a.tokens_saved_per_turn } else { 0 },
            receipt: r,
        });
        store
            .insert(&NewTurn {
                usage,
                turn_index,
                message_id: Some(event.prompt_message_id.get()),
                mode: settings.mode,
                scored,
            })
            .await?;
        self.prune_if_due().await
    }

    async fn prune_if_due(&self) -> Result<(), PluginError> {
        let now = self.now_secs();
        {
            let mut pruned_at = self
                .inner
                .pruned_at
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if now - *pruned_at < DAY_SECS {
                return Ok(());
            }
            *pruned_at = now;
        }
        self.store()?
            .prune_before(now - KEEP_DAYS * DAY_SECS)
            .await
            .map(drop)
    }

    /// Tokens per turn and cache hit rate over the last `days` days.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when reading fails.
    pub async fn stats(&self, days: u32) -> Result<CompactStats, PluginError> {
        let days = days.clamp(1, 90);
        let since = self.now_secs() - i64::from(days) * DAY_SECS;
        let turns = self.store()?.since(since).await?;
        Ok(compact_stats(days, &turns))
    }

    /// The scored turns of the last `days` days, newest first, at most `limit`.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when reading fails.
    pub async fn receipts(
        &self,
        days: u32,
        limit: usize,
    ) -> Result<Vec<CompactReceiptView>, PluginError> {
        let since = self.now_secs() - i64::from(days.clamp(1, 90)) * DAY_SECS;
        let turns = self.store()?.since(since).await?;
        Ok(turns
            .into_iter()
            .rev()
            .filter_map(|t| {
                let receipt = t.receipt?;
                let id = t.message_id.map_or_else(
                    || format!("compact:{}:row-{}", t.room_id, t.id),
                    |m| format!("compact:{}:{m}", t.room_id),
                );
                Some(CompactReceiptView {
                    id,
                    room_id: t.room_id,
                    message_id: t.message_id,
                    at: t.at_secs,
                    turn_index: t.turn_index,
                    mode: t.mode,
                    receipt,
                })
            })
            .take(limit.clamp(1, 1_000))
            .collect())
    }

    /// The settings, shadow-gate readiness, and the last week's numbers.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when reading fails.
    pub async fn summary(&self) -> Result<CompactSummary, PluginError> {
        Ok(CompactSummary {
            settings: self.settings(),
            shadow_gate: self.shadow_gate().await?,
            week: self.stats(7).await?,
        })
    }
}

fn set_in(
    slot: &mut u32,
    value: Option<u32>,
    range: std::ops::RangeInclusive<u32>,
    name: &str,
) -> Result<(), CompactOpError> {
    let Some(value) = value else {
        return Ok(());
    };
    if !range.contains(&value) {
        return Err(CompactOpError::BadRequest(format!(
            "{name} must be between {} and {}",
            range.start(),
            range.end()
        )));
    }
    *slot = value;
    Ok(())
}
