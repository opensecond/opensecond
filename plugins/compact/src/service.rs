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

/// Slot holding either a completed synchronous assessment or a background shadow task.
#[derive(Debug)]
enum PendingSlot {
    Ready(Pending),
    InFlight {
        message_id: MessageId,
        handle: tokio::task::JoinHandle<Pending>,
    },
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
    pending: Mutex<HashMap<RoomId, PendingSlot>>,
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
    ///
    /// In `shadow` mode, scoring runs asynchronously off the synchronous turn-start critical path
    /// and returns [`SessionCompactAction::Keep`] immediately; [`Self::after_turn`] awaits the
    /// spawned task so shadow receipts are still recorded deterministically.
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
        if settings.mode == CompactMode::Shadow {
            let service = self.clone();
            let room = input.room;
            let message_id = input.message_id;
            let handle =
                tokio::spawn(
                    async move { service.score_shadow_turn(room, message_id, settings).await },
                );
            self.replace_pending(room, PendingSlot::InFlight { message_id, handle });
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

    async fn score_shadow_turn(
        &self,
        room: RoomId,
        message_id: MessageId,
        settings: CompactSettings,
    ) -> Pending {
        let Ok(store) = self.store() else {
            return Pending {
                message_id,
                assessment: None,
                acted: false,
            };
        };
        let session = match store.latest_session(room).await {
            Ok(session) => session,
            Err(err) => {
                tracing::warn!(%room, %err, "compact shadow failed reading latest session");
                return Pending {
                    message_id,
                    assessment: None,
                    acted: false,
                };
            }
        };
        let Some(last) = session.last() else {
            return Pending {
                message_id,
                assessment: None,
                acted: false,
            };
        };
        let transcript = self.recent_transcript(room).await;
        let now = self.now_secs();
        let lengths = match store
            .session_lengths(
                room,
                now - SESSION_LENGTH_DAYS * DAY_SECS,
                last.session_id.as_deref(),
            )
            .await
        {
            Ok(lengths) => lengths,
            Err(err) => {
                tracing::warn!(%room, %err, "compact shadow failed reading session lengths");
                return Pending {
                    message_id,
                    assessment: None,
                    acted: false,
                };
            }
        };
        let base = match store.base_tokens(room).await {
            Ok(base) => base.unwrap_or(DEFAULT_BASE_TOKENS),
            Err(err) => {
                tracing::warn!(%room, %err, "compact shadow failed reading base tokens");
                DEFAULT_BASE_TOKENS
            }
        };
        let ledger: Vec<_> = session.iter().map(TurnRecord::ledger).collect();
        let assess_input = AssessInput {
            room,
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
        Pending {
            message_id,
            assessment: assess(&assess_input),
            acted: false,
        }
    }

    fn replace_pending(&self, room: RoomId, slot: PendingSlot) {
        let prev = self
            .inner
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(room, slot);
        if let Some(PendingSlot::InFlight { handle, .. }) = prev {
            handle.abort();
        }
    }

    fn record_pending(
        &self,
        room: RoomId,
        message_id: MessageId,
        assessment: Option<Assessment>,
        acted: bool,
    ) {
        self.replace_pending(
            room,
            PendingSlot::Ready(Pending {
                message_id,
                assessment,
                acted,
            }),
        );
    }

    /// Keeps the finished turn, with its receipt when its start was scored.
    pub(crate) async fn after_turn(&self, event: &TurnCompletedEvent) -> Result<(), PluginError> {
        let settings = self.settings();
        if settings.mode == CompactMode::Off {
            return Ok(());
        }
        let slot = self
            .inner
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&event.room);
        let pending = match slot {
            Some(PendingSlot::Ready(p)) if p.message_id == event.prompt_message_id => Some(p),
            Some(PendingSlot::InFlight { message_id, handle })
                if message_id == event.prompt_message_id =>
            {
                handle.await.ok()
            }
            Some(PendingSlot::InFlight { handle, .. }) => {
                handle.abort();
                None
            }
            _ => None,
        };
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

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use futures_util::future::BoxFuture;
    use opensecond_core::Clock;
    use opensecond_plugin_sdk::{
        PluginContext, PluginError, PluginStorageBackend, PluginStoreHandle, SqlParam, SqlRow,
        TurnMessageSummary, TurnOutcome, TurnReader,
    };
    use serde_json::Value;

    use super::*;

    #[derive(Debug)]
    struct FixedClock(jiff::Timestamp);

    impl Clock for FixedClock {
        fn now(&self) -> jiff::Timestamp {
            self.0
        }
    }

    #[derive(Debug)]
    struct SlowReader;

    impl TurnReader for SlowReader {
        fn recent_messages(
            &self,
            _room: RoomId,
            _limit: usize,
        ) -> BoxFuture<'_, Result<Vec<TurnMessageSummary>, PluginError>> {
            Box::pin(async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                Ok(Vec::new())
            })
        }
    }

    #[derive(Clone, Debug, Default)]
    struct MockStorage {
        inserts: Arc<Mutex<Vec<Vec<SqlParam>>>>,
    }

    impl PluginStorageBackend for MockStorage {
        fn plugin_id(&self) -> &'static str {
            "compact"
        }

        fn table_prefix(&self) -> &'static str {
            "plugin_compact_"
        }

        fn execute<'a>(
            &'a self,
            sql: &'a str,
            params: Vec<SqlParam>,
        ) -> BoxFuture<'a, Result<u64, PluginError>> {
            let inserts = Arc::clone(&self.inserts);
            let is_insert = sql.starts_with("INSERT INTO plugin_compact_turns");
            Box::pin(async move {
                if is_insert {
                    inserts
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(params);
                }
                Ok(1)
            })
        }

        fn query<'a>(
            &'a self,
            sql: &'a str,
            _params: Vec<SqlParam>,
        ) -> BoxFuture<'a, Result<Vec<SqlRow>, PluginError>> {
            let want_turns = sql.contains("ORDER BY id DESC");
            Box::pin(async move {
                if !want_turns {
                    return Ok(Vec::new());
                }
                let mut row = SqlRow::new();
                row.insert("id".to_owned(), serde_json::json!(1));
                row.insert("room_id".to_owned(), serde_json::json!(1));
                row.insert(
                    "session_id".to_owned(),
                    serde_json::json!("sess-shadow-async"),
                );
                row.insert("turn_index".to_owned(), serde_json::json!(1));
                row.insert("message_id".to_owned(), serde_json::json!(1));
                row.insert("at_secs".to_owned(), serde_json::json!(1_769_999_900));
                row.insert("mode".to_owned(), serde_json::json!("shadow"));
                row.insert("model".to_owned(), serde_json::json!("claude-opus-5-5"));
                row.insert("input_tokens".to_owned(), serde_json::json!(100));
                row.insert("cache_read_tokens".to_owned(), serde_json::json!(10_000));
                row.insert("cache_write_tokens".to_owned(), serde_json::json!(1_000));
                row.insert("cache_write_1h_tokens".to_owned(), serde_json::json!(0));
                row.insert("output_tokens".to_owned(), serde_json::json!(200));
                row.insert("api_calls".to_owned(), serde_json::json!(1));
                row.insert("context_tokens".to_owned(), serde_json::json!(12_000));
                row.insert("tool_outputs_json".to_owned(), serde_json::json!("[]"));
                row.insert("compacted".to_owned(), serde_json::json!(0));
                row.insert("fresh_session".to_owned(), serde_json::json!(1));
                row.insert("decision".to_owned(), Value::Null);
                row.insert("action".to_owned(), Value::Null);
                row.insert("net_saving_usd".to_owned(), Value::Null);
                row.insert("tokens_saved_per_turn".to_owned(), Value::Null);
                row.insert("receipt_json".to_owned(), Value::Null);
                Ok(vec![row])
            })
        }

        fn get_setting<'a>(
            &'a self,
            _key: &'a str,
        ) -> BoxFuture<'a, Result<Option<Value>, PluginError>> {
            Box::pin(async { Ok(None) })
        }

        fn set_setting<'a>(
            &'a self,
            _key: &'a str,
            _value: Value,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }

        fn delete_setting<'a>(&'a self, _key: &'a str) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn shadow_before_turn_returns_immediately_without_waiting_on_reader() {
        let storage = MockStorage::default();
        let clock: Arc<dyn Clock> = Arc::new(FixedClock(
            jiff::Timestamp::from_second(1_770_000_000).unwrap(),
        ));
        let ctx = PluginContext::builder(crate::COMPACT_MANIFEST)
            .with_clock(clock)
            .with_plugin_store(PluginStoreHandle::new(Arc::new(storage.clone())))
            .with_turn_reader(Arc::new(SlowReader))
            .build();
        let service = CompactService::default();
        service.init(&ctx).await.unwrap();
        assert_eq!(service.settings().mode, CompactMode::Shadow);

        let input = TurnContextInput {
            room: RoomId::MAIN,
            message_id: MessageId::new(2),
            prompt_preview: "hello".to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 2_000,
            actor_agent_id: None,
            readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
            has_guests_in_room: false,
        };
        let started = Instant::now();
        let action = service.before_turn_compact(&input).await.unwrap();
        let elapsed = started.elapsed();
        assert_eq!(action, SessionCompactAction::Keep);
        assert!(
            elapsed < Duration::from_millis(50),
            "shadow before_turn_compact blocked for {elapsed:?}"
        );

        let usage = opensecond_core::room_context::TurnUsage {
            room: RoomId::MAIN,
            session_id: Some("sess-shadow-async".to_owned()),
            at: jiff::Timestamp::from_second(1_770_000_001).unwrap(),
            input_tokens: 100,
            cache_read_tokens: 10_000,
            cache_write_tokens: 1_000,
            cache_write_1h_tokens: 0,
            output_tokens: 200,
            api_calls: 1,
            context_tokens: 12_000,
            model: Some("claude-opus-5-5".to_owned()),
            compacted: false,
            fresh_session: false,
            tool_outputs: Vec::new(),
        };
        let completed = TurnCompletedEvent {
            room: RoomId::MAIN,
            prompt_message_id: MessageId::new(2),
            reply_message_id: Some(MessageId::new(3)),
            outcome: TurnOutcome::Replied,
            reply_preview: Some("ok".to_owned()),
            tool_count: 0,
            completed_at: jiff::Timestamp::from_second(1_770_000_001).unwrap(),
            usage: Some(usage),
            author_is_guest: false,
        };
        service.after_turn(&completed).await.unwrap();
        let inserts = storage.inserts.lock().unwrap();
        assert_eq!(inserts.len(), 1);
        assert!(
            matches!(inserts[0].last(), Some(SqlParam::Text(_))),
            "expected non-null receipt_json from awaited shadow task: {:?}",
            inserts[0].last()
        );
    }
}
