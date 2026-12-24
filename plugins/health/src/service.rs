//! Stateful coordinator for `HealthPlugin` over `PluginStoreHandle`, read-only
//! `HealthReader`, zero-I/O `before_turn_context` cache, and `KernelEventPublisher`.

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use opensecond_api::health_today::HealthToday;
use opensecond_plugin_sdk::{
    ContextFrame, PluginContext, PluginError, PluginHealth, TaskLifecycleEvent, TurnContextInput,
};
use serde_json::{Value, json};

use crate::HEALTH_PLUGIN_ID;
use crate::dto::{
    HealthConfigUpdateRequest, HealthConfigView, HealthCountsView, HealthDaysQuery,
    HealthDaysResponse, HealthPluginSummaryResponse, HealthSyncEventView, HealthSyncLogQuery,
    HealthSyncLogResponse, HealthSyncStatusView, HealthTodaySnapshotView, HealthWalkClosureView,
    ScreenTimeDaysResponse,
};
use crate::ingest::{DEFAULT_MIN_WALK_MINUTES, DEFAULT_STEPS_TARGET, prompt_mentions_health};
use crate::store::HealthPersistence;

const RECENT_SYNC_EVENTS_LIMIT: usize = 15;
const RECENT_CLOSURES_LIMIT: usize = 15;

#[derive(Debug)]
pub(crate) enum HealthOpError {
    BadRequest(String),
    Internal(PluginError),
}

impl From<PluginError> for HealthOpError {
    fn from(err: PluginError) -> Self {
        Self::Internal(err)
    }
}

#[derive(Debug)]
struct HealthHotCache {
    config: HealthConfigView,
    today: Option<HealthToday>,
}

impl Default for HealthHotCache {
    fn default() -> Self {
        Self {
            config: HealthConfigView {
                turn_context_enabled: true,
                auto_close_walk_tasks: true,
                steps_target: DEFAULT_STEPS_TARGET,
                min_walk_minutes: DEFAULT_MIN_WALK_MINUTES,
            },
            today: None,
        }
    }
}

#[derive(Debug, Default)]
struct HealthStats {
    seq: AtomicU64,
    context_frames_served: AtomicU64,
    task_events_observed: AtomicU64,
}

#[derive(Debug)]
struct HealthServiceInner {
    ctx: OnceLock<PluginContext>,
    persistence: OnceLock<HealthPersistence>,
    hot_cache: RwLock<HealthHotCache>,
    stats: HealthStats,
}

/// Shared coordinator backing `HealthPlugin` hooks, HTTP routes, MCP tools, and kernel shims.
#[derive(Clone, Debug)]
pub(crate) struct HealthPluginService {
    inner: Arc<HealthServiceInner>,
}

impl Default for HealthPluginService {
    fn default() -> Self {
        Self::new()
    }
}

impl HealthPluginService {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(HealthServiceInner {
                ctx: OnceLock::new(),
                persistence: OnceLock::new(),
                hot_cache: RwLock::new(HealthHotCache::default()),
                stats: HealthStats::default(),
            }),
        }
    }

    pub(crate) async fn init(&self, ctx: &PluginContext) -> Result<(), PluginError> {
        let store = ctx.plugin_store()?.clone();
        let reader = ctx.health_reader()?;
        let _ = ctx.task_reader()?;
        let _ = ctx.event_publisher()?;

        let persistence = HealthPersistence::new(store);
        let config = persistence.load_config().await?;
        let today = reader.today().await.unwrap_or(None);

        {
            let mut guard = self
                .inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.config = config;
            guard.today = today;
        }

        drop(self.inner.ctx.set(ctx.clone()));
        drop(self.inner.persistence.set(persistence));
        Ok(())
    }

    pub(crate) fn is_initialized(&self) -> bool {
        self.inner.persistence.get().is_some()
    }

    pub(crate) fn health(&self) -> PluginHealth {
        if !self.is_initialized() {
            return PluginHealth::degraded("Health plugin has not completed initialization");
        }
        let frames = self
            .inner
            .stats
            .context_frames_served
            .load(Ordering::Relaxed);
        let tasks = self
            .inner
            .stats
            .task_events_observed
            .load(Ordering::Relaxed);
        let mut health = PluginHealth::healthy();
        health.message = Some(format!(
            "Health ready (context_frames={frames}, task_events={tasks})"
        ));
        health
    }

    fn require_ctx(&self) -> Result<&PluginContext, PluginError> {
        self.inner.ctx.get().ok_or_else(|| {
            PluginError::Internal("health plugin has not been initialized".to_owned())
        })
    }

    fn require_persistence(&self) -> Result<&HealthPersistence, PluginError> {
        self.inner.persistence.get().ok_or_else(|| {
            PluginError::Internal("health persistence has not been initialized".to_owned())
        })
    }

    fn now_secs(&self) -> i64 {
        self.inner.ctx.get().map_or_else(
            || jiff::Timestamp::now().as_second(),
            |c| c.clock().now().as_second(),
        )
    }

    fn next_id(&self, prefix: &str) -> String {
        let seq = self.inner.stats.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let now_ms = self
            .inner
            .ctx
            .get()
            .map_or_else(jiff::Timestamp::now, |c| c.clock().now())
            .as_millisecond();
        format!("{prefix}-{now_ms}-{seq}")
    }

    fn emit_event(&self, topic: &str, payload: Value) {
        if let Some(ctx) = self.inner.ctx.get()
            && let Ok(publisher) = ctx.event_publisher()
            && let Err(err) = publisher.publish(topic, payload)
        {
            tracing::warn!(%err, topic, "failed publishing health plugin event");
        }
    }

    // ---- Kernel shim coordination helpers ----

    pub(crate) fn config_snapshot(&self) -> HealthConfigView {
        self.inner
            .hot_cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .config
            .clone()
    }

    pub(crate) async fn steps_target_override(&self) -> Result<Option<f64>, PluginError> {
        let Some(store) = self.inner.persistence.get() else {
            return Ok(None);
        };
        store.get_steps_target_override().await
    }

    pub(crate) fn update_today_cache(&self, today: Option<HealthToday>) {
        let mut guard = self
            .inner
            .hot_cache
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        guard.today = today;
    }

    pub(crate) async fn record_sync(
        &self,
        source: &str,
        days_saved: u32,
        note: Option<String>,
        today: Option<HealthToday>,
    ) {
        if today.is_some() {
            self.update_today_cache(today);
        }
        if let Some(store) = self.inner.persistence.get() {
            let entry = HealthSyncEventView {
                event_id: self.next_id("hsync"),
                source: source.to_owned(),
                days_saved,
                note: note.clone(),
                created_at: self.now_secs(),
            };
            if let Err(err) = store.insert_sync_event(&entry).await {
                tracing::warn!(%err, source, "failed persisting health sync event");
            }
        }
        self.emit_event(
            "sync_recorded",
            json!({
                "source": source,
                "daysSaved": days_saved,
                "note": note,
            }),
        );
    }

    pub(crate) async fn record_walk_closure(
        &self,
        day: &str,
        task_id: i64,
        action: &str,
        evidence: &str,
    ) {
        if let Some(store) = self.inner.persistence.get() {
            let entry = HealthWalkClosureView {
                closure_id: self.next_id("hwalk"),
                day: day.to_owned(),
                task_id,
                action: action.to_owned(),
                evidence: evidence.to_owned(),
                created_at: self.now_secs(),
            };
            if let Err(err) = store.insert_walk_closure(&entry).await {
                tracing::warn!(%err, day, task_id, "failed persisting health walk closure");
            }
        }
        self.emit_event(
            "walk_closed",
            json!({
                "day": day,
                "taskId": task_id,
                "action": action,
            }),
        );
    }

    // ---- Microkernel lifecycle hooks ----

    /// Zero-I/O in-memory `before_turn_context` hook (strictly sub-millisecond).
    pub(crate) fn before_turn_context_sync(&self, input: &TurnContextInput) -> Vec<ContextFrame> {
        if input.has_guests_in_room
            || input.readable_scope.is_denied()
            || input.readable_scope.is_guest()
            || input.remaining_token_budget == 0
            || !prompt_mentions_health(&input.prompt_preview)
        {
            return Vec::new();
        }
        let guard = self
            .inner
            .hot_cache
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        if !guard.config.turn_context_enabled {
            return Vec::new();
        }
        let Some(today) = &guard.today else {
            return Vec::new();
        };
        if today.steps.is_none() && today.exercise_min.is_none() && today.move_min.is_none() {
            return Vec::new();
        }
        let summary = format_today_line(today);
        drop(guard);

        let content = fit_text_to_budget(&summary, input.remaining_token_budget);
        if content.is_empty() {
            return Vec::new();
        }
        let estimated_tokens = estimate_tokens(&content);
        if estimated_tokens > input.remaining_token_budget {
            return Vec::new();
        }
        self.inner
            .stats
            .context_frames_served
            .fetch_add(1, Ordering::Relaxed);
        vec![ContextFrame {
            id: "health-today".to_owned(),
            source_plugin: Cow::Borrowed(HEALTH_PLUGIN_ID),
            priority: 40,
            estimated_tokens,
            content,
            ttl_turns: 1,
        }]
    }

    pub(crate) fn on_task_event_sync(&self, _event: &TaskLifecycleEvent) {
        self.inner
            .stats
            .task_events_observed
            .fetch_add(1, Ordering::Relaxed);
    }

    // ---- API & Tool operations ----

    pub(crate) async fn summary(&self) -> Result<HealthPluginSummaryResponse, HealthOpError> {
        let ctx = self.require_ctx()?;
        let store = self.require_persistence()?;
        let reader = ctx.health_reader()?;

        let config = store.load_config().await?;
        let today_opt = reader.today().await?;
        self.update_today_cache(today_opt.clone());
        let sync_snap = reader.sync_snapshot().await?;
        let sync_events_count = store.count_sync_events().await?;
        let walk_closures_count = store.count_walk_closures().await?;
        let recent_sync_events = store.list_sync_events(RECENT_SYNC_EVENTS_LIMIT).await?;
        let recent_walk_closures = store.list_walk_closures(RECENT_CLOSURES_LIMIT).await?;

        let today = match today_opt {
            Some(t) => HealthTodaySnapshotView {
                date: t.date,
                steps: t.steps,
                exercise_min: t.exercise_min,
                move_min: t.move_min,
                steps_target: t.steps_target,
                open_walk_tasks: t.tasks.len(),
            },
            None => HealthTodaySnapshotView {
                steps_target: config.steps_target,
                ..HealthTodaySnapshotView::default()
            },
        };

        Ok(HealthPluginSummaryResponse {
            plugin_id: HEALTH_PLUGIN_ID.to_owned(),
            config,
            today,
            sync: HealthSyncStatusView {
                health_at: sync_snap.health_at,
                screentime_at: sync_snap.screentime_at,
                time_zone: sync_snap.time_zone,
                not_sent_why: sync_snap.not_sent_why,
                not_sent_at: sync_snap.not_sent_at,
                logged_walk_days: sync_snap.logged_walk_days,
            },
            counts: HealthCountsView {
                sync_events_count,
                walk_closures_count,
                context_frames_served: self
                    .inner
                    .stats
                    .context_frames_served
                    .load(Ordering::Relaxed),
                task_events_observed: self
                    .inner
                    .stats
                    .task_events_observed
                    .load(Ordering::Relaxed),
            },
            recent_sync_events,
            recent_walk_closures,
        })
    }

    pub(crate) async fn update_config(
        &self,
        req: HealthConfigUpdateRequest,
    ) -> Result<HealthConfigView, HealthOpError> {
        let store = self.require_persistence()?;
        if let Some(enabled) = req.turn_context_enabled {
            store.set_turn_context_enabled(enabled).await?;
        }
        if let Some(auto_close) = req.auto_close_walk_tasks {
            store.set_auto_close_walk_tasks(auto_close).await?;
        }
        if let Some(target) = req.steps_target {
            if !target.is_finite() {
                return Err(HealthOpError::BadRequest(
                    "stepsTarget must be finite".to_owned(),
                ));
            }
            store.set_steps_target(target).await?;
        }
        if let Some(min_walk) = req.min_walk_minutes {
            if !min_walk.is_finite() {
                return Err(HealthOpError::BadRequest(
                    "minWalkMinutes must be finite".to_owned(),
                ));
            }
            store.set_min_walk_minutes(min_walk).await?;
        }

        let updated = store.load_config().await?;
        {
            let mut guard = self
                .inner
                .hot_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.config = updated.clone();
        }
        self.emit_event(
            "config_updated",
            serde_json::to_value(&updated).unwrap_or(Value::Null),
        );
        Ok(updated)
    }

    pub(crate) async fn list_days(
        &self,
        query: HealthDaysQuery,
    ) -> Result<HealthDaysResponse, HealthOpError> {
        let ctx = self.require_ctx()?;
        let reader = ctx.health_reader()?;
        let limit = u64::from(query.days.unwrap_or(7).clamp(1, 90));
        let days = reader.recent_health_days(limit).await?;
        let snap = reader.sync_snapshot().await?;
        Ok(HealthDaysResponse {
            last_sync: snap.health_at,
            days,
        })
    }

    pub(crate) async fn list_screentime(
        &self,
        query: HealthDaysQuery,
    ) -> Result<ScreenTimeDaysResponse, HealthOpError> {
        let ctx = self.require_ctx()?;
        let reader = ctx.health_reader()?;
        let lookback = i64::from(query.days.unwrap_or(7).clamp(1, 90));
        let days = reader.recent_screentime_days(lookback).await?;
        let snap = reader.sync_snapshot().await?;
        Ok(ScreenTimeDaysResponse {
            last_sync: snap.screentime_at,
            days,
        })
    }

    pub(crate) async fn list_sync_log(
        &self,
        query: HealthSyncLogQuery,
    ) -> Result<HealthSyncLogResponse, HealthOpError> {
        let store = self.require_persistence()?;
        let limit = query.limit.unwrap_or(20).clamp(1, 100);
        let sync_events = store.list_sync_events(limit).await?;
        let walk_closures = store.list_walk_closures(limit).await?;
        Ok(HealthSyncLogResponse {
            sync_events,
            walk_closures,
        })
    }
}

fn format_today_line(today: &HealthToday) -> String {
    let steps = today
        .steps
        .map_or_else(|| "—".to_owned(), |s| format!("{s:.0}"));
    let target = format!("{:.0}", today.steps_target);
    let exercise = today
        .exercise_min
        .map_or_else(|| "—".to_owned(), |m| format!("{m:.0} min"));
    let move_part = today
        .move_min
        .map_or_else(String::new, |m| format!(", walk {m:.0} min"));
    format!(
        "Today's Apple Health ({date}): {steps}/{target} steps, exercise {exercise}{move_part}.",
        date = today.date
    )
}

fn estimate_tokens(text: &str) -> u32 {
    let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    chars.saturating_add(3) / 4
}

fn fit_text_to_budget(text: &str, max_tokens: u32) -> String {
    let max_chars = usize::try_from(max_tokens.saturating_mul(4)).unwrap_or(usize::MAX);
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    if max_chars <= 3 {
        return String::new();
    }
    let mut out: String = text.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}
