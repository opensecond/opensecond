//! Per-room conversation context window usage service, SQLite persistence, live SSE
//! notifications, and synced visibility preference (`showContextIndicator`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use opensecond_api::room_context::{RoomContextEvent, RoomContextUsage};
use opensecond_core::room_context::{
    RoomContextSnapshot, TurnUsage, fallback_context_window, percent_of,
};
use opensecond_core::{Clock, RoomId};
use opensecond_db::{DbError, RoomContextStore, SettingKey, SettingStore, TurnUsageStore};
use tokio::sync::broadcast;

use crate::convert::{room_to_api, timestamp_to_api};
use crate::services::live::LiveHub;

/// Default setting for whether clients display the optional context indicator (`true`).
pub const SHOW_CONTEXT_INDICATOR_DEFAULT: bool = true;

/// Setting key storing the synced `showContextIndicator` boolean.
#[must_use]
pub const fn show_context_indicator_key() -> SettingKey<bool> {
    SettingKey::new("showContextIndicator")
}

/// Capacity of the broadcast channel for `room_context` SSE events.
const EVENTS_CAPACITY: usize = 64;

/// Broadcast hub for `room_context` SSE events.
#[derive(Clone, Debug)]
pub struct RoomContextEvents {
    sender: broadcast::Sender<RoomContextEvent>,
    versioner: Arc<std::sync::OnceLock<crate::services::state_version::StateVersioner>>,
}

impl Default for RoomContextEvents {
    fn default() -> Self {
        let (sender, _) = broadcast::channel(EVENTS_CAPACITY);
        Self {
            sender,
            versioner: Arc::default(),
        }
    }
}

impl RoomContextEvents {
    /// Attaches the [`StateVersioner`](crate::services::state_version::StateVersioner) bumped on
    /// per-room context updates.
    pub fn use_versioner(&self, versioner: crate::services::state_version::StateVersioner) {
        drop(self.versioner.set(versioner));
    }

    /// Emits a room context update or reset to all connected SSE subscribers.
    pub fn send(&self, event: RoomContextEvent) {
        if let Some(versioner) = self.versioner.get() {
            versioner.bump_room(RoomId::new(event.room.get()));
        }
        drop(self.sender.send(event));
    }

    /// Subscribes to subsequent room context window updates.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<RoomContextEvent> {
        self.sender.subscribe()
    }
}

/// Raw context usage update reported by an agent engine step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextInput {
    /// Occupied conversation context tokens for the latest turn or step.
    pub used_tokens: u64,
    /// Effective context window size (`0` triggers [`fallback_context_window`]).
    pub max_tokens: u64,
    /// Non-cached input tokens from the latest step, when reported.
    pub input_tokens: Option<u64>,
    /// Cache-read input tokens from the latest step, when reported.
    pub cache_read_tokens: Option<u64>,
    /// Cache-write input tokens from the latest step, when reported.
    pub cache_write_tokens: Option<u64>,
    /// Model identifier associated with the reading, when known.
    pub model: Option<String>,
    /// `true` when window size or token count is a fallback estimate.
    pub estimated: bool,
}

/// How long finished turns' token counts are kept (`room_turn_usage`).
pub const TURN_USAGE_KEEP_DAYS: i64 = 90;

/// Persists per-room conversation context usage and broadcasts live `room_context` SSE updates.
#[derive(Clone, Debug)]
pub struct RoomContextService {
    store: RoomContextStore,
    settings: SettingStore,
    live: LiveHub,
    clock: Arc<dyn Clock>,
    events: RoomContextEvents,
    turns: Option<TurnUsageStore>,
    /// Each room's last finished turn, until the after-turn hook takes it.
    last_turn: Arc<Mutex<HashMap<RoomId, TurnUsage>>>,
    /// When old turns were last pruned (epoch seconds).
    pruned_at: Arc<Mutex<i64>>,
}

impl RoomContextService {
    /// Creates a new [`RoomContextService`].
    #[must_use]
    pub fn new(
        store: RoomContextStore,
        settings: SettingStore,
        live: LiveHub,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            store,
            settings,
            live,
            clock,
            events: RoomContextEvents::default(),
            turns: None,
            last_turn: Arc::default(),
            pruned_at: Arc::default(),
        }
    }

    /// Keeps every finished turn's token counts in `turns` (`room_turn_usage`).
    #[must_use]
    pub fn with_turn_log(mut self, turns: TurnUsageStore) -> Self {
        self.turns = Some(turns);
        self
    }

    /// Keeps one finished turn's token counts, and holds it for [`Self::take_turn`]. Turns
    /// older than [`TURN_USAGE_KEEP_DAYS`] are pruned at most once a day.
    ///
    /// # Errors
    ///
    /// [`DbError`] when writing SQLite fails (the turn is still held for the hook).
    pub async fn record_turn(&self, turn: TurnUsage) -> Result<(), DbError> {
        let room = turn.room;
        let kept = match &self.turns {
            Some(turns) => turns.insert(&turn).await,
            None => Ok(()),
        };
        self.last_turn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(room, turn);
        kept?;
        self.prune_if_due().await
    }

    /// Takes `room`'s last finished turn, if one is held (the after-turn hook's copy).
    #[must_use]
    pub fn take_turn(&self, room: RoomId) -> Option<TurnUsage> {
        self.last_turn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&room)
    }

    async fn prune_if_due(&self) -> Result<(), DbError> {
        let Some(turns) = &self.turns else {
            return Ok(());
        };
        let now = self.clock.now();
        {
            let mut pruned_at = self
                .pruned_at
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if now.as_second() - *pruned_at < 86_400 {
                return Ok(());
            }
            *pruned_at = now.as_second();
        }
        let cutoff = now
            .checked_sub(jiff::SignedDuration::from_hours(24 * TURN_USAGE_KEEP_DAYS))
            .unwrap_or(now);
        turns.prune_before(cutoff).await.map(drop)
    }

    /// Broadcast channel for live SSE `room_context` events.
    #[must_use]
    pub fn events(&self) -> &RoomContextEvents {
        &self.events
    }

    /// Returns `room`'s latest persisted context snapshot, or `None` when none exists yet.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading SQLite fails.
    pub async fn get(&self, room: RoomId) -> Result<Option<RoomContextUsage>, DbError> {
        Ok(self.store.get(room).await?.as_ref().map(snapshot_to_api))
    }

    /// Returns whether apps should display the optional conversation context indicator (`true`
    /// unless overridden).
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading SQLite fails.
    pub async fn show_indicator(&self) -> Result<bool, DbError> {
        Ok(self
            .settings
            .get(&show_context_indicator_key())
            .await?
            .unwrap_or(SHOW_CONTEXT_INDICATOR_DEFAULT))
    }

    /// Sets the synced `showContextIndicator` preference.
    ///
    /// # Errors
    ///
    /// [`DbError`] when writing SQLite fails.
    pub async fn set_show_indicator(&self, show: bool) -> Result<(), DbError> {
        self.settings
            .set(&show_context_indicator_key(), &show)
            .await
    }

    /// Persists a fresh context usage measurement for `room` and notifies live listeners.
    ///
    /// Preserves any existing `compacted_at` timestamp from the same session and normalizes
    /// fallback windows when `input.max_tokens == 0`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading or writing SQLite fails.
    pub async fn record_usage(
        &self,
        room: RoomId,
        input: ContextInput,
    ) -> Result<RoomContextUsage, DbError> {
        let existing = self.store.get(room).await?;
        let compacted_at = existing.as_ref().and_then(|s| s.compacted_at);
        let model = clean_model(input.model).or_else(|| existing.and_then(|s| s.model));
        let (max_tokens, estimated) = if input.max_tokens > 0 {
            (input.max_tokens, input.estimated)
        } else {
            (fallback_context_window(model.as_deref()), true)
        };
        let snapshot = RoomContextSnapshot {
            room,
            used_tokens: input.used_tokens,
            max_tokens,
            percent: percent_of(input.used_tokens, max_tokens),
            input_tokens: input.input_tokens,
            cache_read_tokens: input.cache_read_tokens,
            cache_write_tokens: input.cache_write_tokens,
            model,
            estimated,
            compacted_at,
            updated_at: self.clock.now(),
        };
        self.persist_and_emit(snapshot).await
    }

    /// Refines `room`'s existing snapshot with an explicit context window from `result.modelUsage`.
    ///
    /// Returns `Ok(None)` when `max_tokens == 0` or `room` has no recorded snapshot yet.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading or writing SQLite fails.
    pub async fn refine_window(
        &self,
        room: RoomId,
        max_tokens: u64,
        model: Option<String>,
    ) -> Result<Option<RoomContextUsage>, DbError> {
        if max_tokens == 0 {
            return Ok(None);
        }
        let Some(mut existing) = self.store.get(room).await? else {
            return Ok(None);
        };
        let next_model = clean_model(model).or_else(|| existing.model.clone());
        let next_percent = percent_of(existing.used_tokens, max_tokens);
        if existing.max_tokens == max_tokens
            && existing.percent == next_percent
            && !existing.estimated
            && existing.model == next_model
        {
            return Ok(Some(snapshot_to_api(&existing)));
        }
        existing.max_tokens = max_tokens;
        existing.percent = next_percent;
        existing.estimated = false;
        existing.model = next_model;
        existing.updated_at = self.clock.now();
        let api = self.persist_and_emit(existing).await?;
        Ok(Some(api))
    }

    /// Records a session compaction boundary for `room`, updating `compacted_at` and resetting
    /// occupancy to `post_tokens` (or `0`, marked `estimated = true`, when `post_tokens` is
    /// absent).
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading or writing SQLite fails.
    pub async fn record_compacted(
        &self,
        room: RoomId,
        post_tokens: Option<u64>,
        model: Option<String>,
        known_window: Option<u64>,
    ) -> Result<RoomContextUsage, DbError> {
        let existing = self.store.get(room).await?;
        let now = self.clock.now();
        let resolved_model =
            clean_model(model).or_else(|| existing.as_ref().and_then(|s| s.model.clone()));
        let (max_tokens, window_estimated) = if let Some(w) = known_window.filter(|&w| w > 0) {
            (w, false)
        } else if let Some(prev) = existing.as_ref().filter(|s| s.max_tokens > 0) {
            (prev.max_tokens, prev.estimated)
        } else {
            (fallback_context_window(resolved_model.as_deref()), true)
        };
        let used_tokens = post_tokens.unwrap_or(0);
        let estimated = window_estimated || post_tokens.is_none();
        let snapshot = RoomContextSnapshot {
            room,
            used_tokens,
            max_tokens,
            percent: percent_of(used_tokens, max_tokens),
            input_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            model: resolved_model,
            estimated,
            compacted_at: Some(now),
            updated_at: now,
        };
        self.persist_and_emit(snapshot).await
    }

    /// Persists a context usage snapshot forwarded from a remote runner hut session.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading or writing SQLite fails.
    pub async fn record_remote(
        &self,
        room: RoomId,
        usage: RoomContextUsage,
    ) -> Result<RoomContextUsage, DbError> {
        let existing = self.store.get(room).await?;
        let model =
            clean_model(usage.model).or_else(|| existing.as_ref().and_then(|s| s.model.clone()));
        let (max_tokens, estimated) = if usage.max_tokens > 0 {
            (usage.max_tokens, usage.estimated)
        } else {
            (fallback_context_window(model.as_deref()), true)
        };
        let compacted_at = usage
            .compacted_at
            .as_ref()
            .and_then(|t| t.as_str().parse::<jiff::Timestamp>().ok())
            .or_else(|| existing.and_then(|s| s.compacted_at));
        let updated_at = usage
            .updated_at
            .as_str()
            .parse::<jiff::Timestamp>()
            .unwrap_or_else(|_| self.clock.now());
        let snapshot = RoomContextSnapshot {
            room,
            used_tokens: usage.used_tokens,
            max_tokens,
            percent: percent_of(usage.used_tokens, max_tokens),
            input_tokens: usage.input_tokens,
            cache_read_tokens: usage.cache_read_tokens,
            cache_write_tokens: usage.cache_write_tokens,
            model,
            estimated,
            compacted_at,
            updated_at,
        };
        self.persist_and_emit(snapshot).await
    }

    /// Clears `room`'s persisted context snapshot (e.g. when a new session replaces an
    /// unresumable one) and notifies live subscribers when a snapshot was removed.
    ///
    /// # Errors
    ///
    /// [`DbError`] when deleting from SQLite fails.
    pub async fn clear(&self, room: RoomId) -> Result<(), DbError> {
        let removed = self.store.clear(room).await?;
        self.live.set_context_if_working(room, None);
        if removed {
            self.events.send(RoomContextEvent {
                room: room_to_api(room),
                context: None,
            });
        }
        Ok(())
    }

    /// Clears `room`'s persisted context snapshot and always emits `RoomContextEvent { context: None }`
    /// so subscribers reset immediately on unified "start afresh" and failover resets.
    ///
    /// # Errors
    ///
    /// [`DbError`] when deleting from SQLite fails.
    pub async fn clear_and_emit(&self, room: RoomId) -> Result<(), DbError> {
        let _ = self.store.clear(room).await?;
        self.live.set_context_if_working(room, None);
        self.events.send(RoomContextEvent {
            room: room_to_api(room),
            context: None,
        });
        Ok(())
    }

    async fn persist_and_emit(
        &self,
        snapshot: RoomContextSnapshot,
    ) -> Result<RoomContextUsage, DbError> {
        let room = snapshot.room;
        self.store.upsert(&snapshot).await?;
        let api = snapshot_to_api(&snapshot);
        self.live.set_context_if_working(room, Some(api.clone()));
        self.events.send(RoomContextEvent {
            room: room_to_api(room),
            context: Some(api.clone()),
        });
        Ok(api)
    }
}

/// Converts a domain [`RoomContextSnapshot`] into the HTTP/SSE API type.
#[must_use]
pub(crate) fn snapshot_to_api(snapshot: &RoomContextSnapshot) -> RoomContextUsage {
    RoomContextUsage {
        used_tokens: snapshot.used_tokens,
        max_tokens: snapshot.max_tokens,
        percent: snapshot.percent,
        input_tokens: snapshot.input_tokens,
        cache_read_tokens: snapshot.cache_read_tokens,
        cache_write_tokens: snapshot.cache_write_tokens,
        model: snapshot.model.clone(),
        estimated: snapshot.estimated,
        compacted_at: snapshot.compacted_at.map(timestamp_to_api),
        updated_at: timestamp_to_api(snapshot.updated_at),
    }
}

fn clean_model(model: Option<String>) -> Option<String> {
    model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty())
}
