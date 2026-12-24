//! Stateful coordinator for `BriefingsPlugin` over `PluginStoreHandle`, read-only kernel
//! readers, `ReportTracker`, and `KernelEventPublisher`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use opensecond_core::RoomId;
use opensecond_core::memory::cut;
use opensecond_core::task::Status as CoreTaskStatus;
use opensecond_plugin_sdk::{
    CalendarEventSummary, ContextFrame, MemorySnapshot, PluginContext, PluginError, PluginHealth,
    SignalEvent, TaskLifecycleEvent, TaskLifecycleKind, TurnContextInput,
};
use serde_json::{Value, json};

use crate::digest::{DigestInputs, build_context_frame, render_digest};
use crate::dto::{
    BriefingsConfigUpdateRequest, BriefingsConfigView, BriefingsDigestGenerateRequest,
    BriefingsDigestResponse, BriefingsPrepActionRequest, BriefingsPrepView,
    BriefingsReportDigestView, BriefingsReportHitView, BriefingsRunView, BriefingsRunsQuery,
    BriefingsRunsResponse, BriefingsSummaryResponse,
};
use crate::meeting_prep::{
    MeetingEventInput, PlannedMeetingPrep, format_local_time, format_prep_brief, prep_window,
};
use crate::report::ReportTracker;
use crate::store::BriefingsPersistence;

const ACTIVE_PREPS_LIMIT: usize = 25;
const RECENT_RUNS_LIMIT: usize = 20;
const RECENT_SIGNALS_LIMIT: usize = 20;

/// Structured domain/infrastructure error mapped to HTTP status codes or MCP refusals.
#[derive(Debug)]
pub(crate) enum BriefingsOpError {
    NotFound(String),
    BadRequest(String),
    Internal(PluginError),
}

impl From<PluginError> for BriefingsOpError {
    fn from(err: PluginError) -> Self {
        Self::Internal(err)
    }
}

#[derive(Debug, Default)]
struct BriefingsStats {
    run_seq: AtomicU64,
    context_frames_served: AtomicU64,
    task_events_observed: AtomicU64,
    signal_events_observed: AtomicU64,
}

#[derive(Debug)]
struct BriefingsServiceInner {
    ctx: OnceLock<PluginContext>,
    persistence: OnceLock<BriefingsPersistence>,
    report: ReportTracker,
    stats: BriefingsStats,
    inflight_prep_titles: Mutex<HashMap<String, usize>>,
}

/// RAII guard preventing `on_task_event` from emitting duplicate synthetic preps while
/// `MeetingPrep::tick` is dispatching the corresponding task.
#[derive(Debug)]
pub struct MeetingPrepDispatchGuard {
    inner: Arc<BriefingsServiceInner>,
    title: String,
}

impl Drop for MeetingPrepDispatchGuard {
    fn drop(&mut self) {
        let mut guard = self
            .inner
            .inflight_prep_titles
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = guard.get_mut(&self.title) {
            if *count <= 1 {
                guard.remove(&self.title);
            } else {
                *count -= 1;
            }
        }
    }
}

/// Shared, cheaply cloneable coordinator backing `BriefingsPlugin` hooks, HTTP routes, MCP
/// tools, and kernel shims.
#[derive(Clone, Debug)]
pub(crate) struct BriefingsService {
    inner: Arc<BriefingsServiceInner>,
}

impl Default for BriefingsService {
    fn default() -> Self {
        Self::new()
    }
}

impl BriefingsService {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(BriefingsServiceInner {
                ctx: OnceLock::new(),
                persistence: OnceLock::new(),
                report: ReportTracker::new(),
                stats: BriefingsStats::default(),
                inflight_prep_titles: Mutex::new(HashMap::new()),
            }),
        }
    }

    pub(crate) fn begin_meeting_prep_dispatch(&self, task_title: &str) -> MeetingPrepDispatchGuard {
        {
            let mut guard = self
                .inner
                .inflight_prep_titles
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *guard.entry(task_title.to_owned()).or_insert(0) += 1;
        }
        MeetingPrepDispatchGuard {
            inner: Arc::clone(&self.inner),
            title: task_title.to_owned(),
        }
    }

    pub(crate) fn init(&self, ctx: &PluginContext) -> Result<(), PluginError> {
        let store = ctx.plugin_store()?.clone();
        let _ = ctx.task_reader()?;
        let _ = ctx.room_reader()?;
        let _ = ctx.turn_reader()?;
        let _ = ctx.calendar_reader()?;
        let _ = ctx.memory_reader()?;
        let _ = ctx.event_publisher()?;
        drop(self.inner.ctx.set(ctx.clone()));
        drop(self.inner.persistence.set(BriefingsPersistence::new(store)));
        Ok(())
    }

    pub(crate) fn is_initialized(&self) -> bool {
        self.inner.persistence.get().is_some()
    }

    pub(crate) fn report_tracker(&self) -> ReportTracker {
        self.inner.report.clone()
    }

    pub(crate) fn health(&self) -> PluginHealth {
        if !self.is_initialized() {
            return PluginHealth::degraded("Briefings plugin has not completed initialization");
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
        let signals = self
            .inner
            .stats
            .signal_events_observed
            .load(Ordering::Relaxed);
        let mut health = PluginHealth::healthy();
        health.message = Some(format!(
            "Briefings ready (context_frames={frames}, tasks={tasks}, signals={signals})"
        ));
        health
    }

    fn require_ctx(&self) -> Result<&PluginContext, PluginError> {
        self.inner.ctx.get().ok_or_else(|| {
            PluginError::Internal("briefings plugin has not been initialized".to_owned())
        })
    }

    fn require_persistence(&self) -> Result<&BriefingsPersistence, PluginError> {
        self.inner.persistence.get().ok_or_else(|| {
            PluginError::Internal("briefings persistence has not been initialized".to_owned())
        })
    }

    fn now_secs(&self) -> i64 {
        self.inner.ctx.get().map_or_else(
            || jiff::Timestamp::now().as_second(),
            |c| c.clock().now().as_second(),
        )
    }

    fn next_run_id(&self, kind: &str) -> String {
        let seq = self.inner.stats.run_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let now_ms = self
            .inner
            .ctx
            .get()
            .map_or_else(jiff::Timestamp::now, |c| c.clock().now())
            .as_millisecond();
        format!("{kind}-{now_ms}-{seq}")
    }

    fn emit_event(&self, topic: &str, payload: Value) {
        if let Some(ctx) = self.inner.ctx.get()
            && let Ok(publisher) = ctx.event_publisher()
            && let Err(err) = publisher.publish(topic, payload)
        {
            tracing::warn!(%err, topic, "failed publishing briefings plugin event");
        }
    }

    // ---- Kernel shim delegation helpers ----

    pub(crate) async fn meeting_prep_enabled_override(&self) -> Result<Option<bool>, PluginError> {
        self.require_persistence()?
            .meeting_prep_enabled_override()
            .await
    }

    pub(crate) async fn sync_meeting_prep_enabled(&self, enabled: bool) -> Result<(), PluginError> {
        self.require_persistence()?
            .set_meeting_prep_enabled(enabled)
            .await?;
        self.emit_event("config_updated", json!({ "meetingPrepEnabled": enabled }));
        Ok(())
    }

    pub(crate) async fn nightly_review_enabled_override(
        &self,
    ) -> Result<Option<bool>, PluginError> {
        self.require_persistence()?
            .nightly_review_enabled_override()
            .await
    }

    pub(crate) async fn sync_nightly_review_enabled(
        &self,
        enabled: bool,
    ) -> Result<(), PluginError> {
        self.require_persistence()?
            .set_nightly_review_enabled(enabled)
            .await?;
        self.emit_event("config_updated", json!({ "nightlyReviewEnabled": enabled }));
        Ok(())
    }

    pub(crate) async fn record_meeting_prep_dispatched(
        &self,
        plan: &PlannedMeetingPrep,
        task_id: Option<i64>,
    ) -> Result<(), PluginError> {
        let store = self.require_persistence()?;
        let now = self.now_secs();
        let mut status = "active".to_owned();
        let mut created_at = now;
        if let Some(tid) = task_id {
            let synthetic_key = format!("task:{tid}");
            if let Some(existing) = store.get_prep(&synthetic_key).await?
                && existing.dedup_key != plan.dedup_key
            {
                if !existing.status.is_empty() {
                    status = existing.status;
                }
                created_at = existing.created_at;
                let _ = store.delete_prep(&synthetic_key).await?;
            }
        }
        let prep = BriefingsPrepView {
            dedup_key: plan.dedup_key.clone(),
            meeting_title: plan.title.clone(),
            meeting_start: plan.start.clone(),
            local_time: plan.local_time.clone(),
            location: plan.location.clone(),
            people_count: plan.people_count,
            task_id,
            status,
            brief_text: plan.task_body.clone(),
            created_at,
            updated_at: now,
        };
        store.upsert_prep(&prep).await?;

        let run = BriefingsRunView {
            run_id: self.next_run_id("meeting_prep"),
            kind: "meeting_prep".to_owned(),
            status: "dispatched".to_owned(),
            title: plan.task_title.clone(),
            summary: cut(&plan.task_body, 280).to_owned(),
            room_id: Some(RoomId::MAIN.get()),
            task_id,
            include_in_context: false,
            created_at: now,
        };
        store
            .save_run(
                &run,
                &json!({
                    "dedupKey": plan.dedup_key,
                    "localTime": plan.local_time,
                }),
            )
            .await?;

        self.emit_event(
            "prep_created",
            json!({
                "dedupKey": plan.dedup_key,
                "meetingTitle": plan.title,
                "taskId": task_id,
            }),
        );
        Ok(())
    }

    pub(crate) async fn record_nightly_review_run(
        &self,
        kept: usize,
        held: usize,
        triage: usize,
        weekly: bool,
        asked: bool,
        day: Option<&str>,
    ) -> Result<(), PluginError> {
        let store = self.require_persistence()?;
        let now = self.now_secs();
        if let Some(day) = day {
            store.set_last_nightly_run_day(day).await?;
        }
        let title = if weekly {
            "Weekly & Nightly Memory Review".to_owned()
        } else {
            "Nightly Memory Review".to_owned()
        };
        let summary = format!(
            "Kept {kept} quiet trial(s), held {held} repeated trial(s), queued {triage} \
             candidate(s){}.",
            if asked {
                "; briefed assistant in Main"
            } else {
                ""
            }
        );
        let run = BriefingsRunView {
            run_id: self.next_run_id("nightly_review"),
            kind: "nightly_review".to_owned(),
            status: "completed".to_owned(),
            title,
            summary,
            room_id: asked.then_some(RoomId::MAIN.get()),
            task_id: None,
            include_in_context: false,
            created_at: now,
        };
        store
            .save_run(
                &run,
                &json!({
                    "kept": kept,
                    "held": held,
                    "triage": triage,
                    "weekly": weekly,
                    "asked": asked,
                }),
            )
            .await?;
        self.emit_event(
            "nightly_completed",
            json!({
                "kept": kept,
                "held": held,
                "triage": triage,
                "weekly": weekly,
                "asked": asked,
            }),
        );
        Ok(())
    }

    // ---- Microkernel lifecycle hooks ----

    pub(crate) async fn before_turn_context(
        &self,
        input: &TurnContextInput,
    ) -> Result<Vec<ContextFrame>, PluginError> {
        if input.has_guests_in_room
            || input.readable_scope.is_denied()
            || input.readable_scope.is_guest()
        {
            return Ok(Vec::new());
        }
        let Some(store) = self.inner.persistence.get() else {
            return Ok(Vec::new());
        };
        let config = store.load_config().await?;
        let active_preps = if config.meeting_prep_enabled {
            store.list_preps(Some("active"), 5).await?
        } else {
            Vec::new()
        };
        let context_runs = store.list_context_runs(3).await?;
        let Some(frame) = build_context_frame(
            input,
            &active_preps,
            &context_runs,
            config.context_token_budget,
        ) else {
            return Ok(Vec::new());
        };
        self.inner
            .stats
            .context_frames_served
            .fetch_add(1, Ordering::Relaxed);
        Ok(vec![frame])
    }

    pub(crate) async fn on_task_event(
        &self,
        event: &TaskLifecycleEvent,
    ) -> Result<(), PluginError> {
        self.inner
            .stats
            .task_events_observed
            .fetch_add(1, Ordering::Relaxed);
        let Some(store) = self.inner.persistence.get() else {
            return Ok(());
        };
        let task_id = event.task_id.get();
        let now = event.occurred_at.as_second();

        let next_status = match event.kind {
            TaskLifecycleKind::Done => Some("done"),
            TaskLifecycleKind::StatusChanged => match event.status {
                Some(CoreTaskStatus::Done | CoreTaskStatus::Canceled) => Some("done"),
                Some(_) => Some("active"),
                None => None,
            },
            _ => None,
        };

        if let Some(status) = next_status {
            let affected = store
                .update_prep_status_by_task(task_id, status, now)
                .await?;
            if affected > 0 {
                self.emit_event(
                    "prep_updated",
                    json!({ "taskId": task_id, "status": status }),
                );
            }
            return Ok(());
        }

        if event.kind == TaskLifecycleKind::Created
            && let Some(title) = event.title.as_deref()
            && let Some(rest) = title.strip_prefix("Prep: ")
        {
            let is_inflight = {
                let guard = self
                    .inner
                    .inflight_prep_titles
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                guard.contains_key(title)
            };
            if is_inflight {
                return Ok(());
            }
            let existing = store.list_preps(None, 50).await?;
            let already_tracked = existing.iter().any(|prep| {
                prep.task_id == Some(task_id)
                    || format!("{} at {}", prep.meeting_title, prep.local_time) == rest
            });
            if !already_tracked {
                let prep = BriefingsPrepView {
                    dedup_key: format!("task:{task_id}"),
                    meeting_title: rest.to_owned(),
                    meeting_start: event.occurred_at.to_string(),
                    local_time: format_local_time(
                        &event.occurred_at.to_string(),
                        self.require_ctx()?.time_zone(),
                    ),
                    location: None,
                    people_count: None,
                    task_id: Some(task_id),
                    status: "active".to_owned(),
                    brief_text: event.summary.clone().unwrap_or_default(),
                    created_at: now,
                    updated_at: now,
                };
                store.upsert_prep(&prep).await?;
                self.emit_event(
                    "prep_created",
                    json!({
                        "dedupKey": prep.dedup_key,
                        "meetingTitle": prep.meeting_title,
                        "taskId": task_id,
                    }),
                );
            }
        }
        Ok(())
    }

    pub(crate) async fn on_signal_event(&self, event: &SignalEvent) -> Result<(), PluginError> {
        self.inner
            .stats
            .signal_events_observed
            .fetch_add(1, Ordering::Relaxed);
        let Some(store) = self.inner.persistence.get() else {
            return Ok(());
        };
        let Some(classified_as) = classify_briefing_signal(event) else {
            return Ok(());
        };
        let now = event.timestamp.as_second();
        store.record_signal(event, classified_as, now).await?;
        self.emit_event(
            "signal_received",
            json!({
                "signalId": event.id,
                "source": event.source,
                "kind": event.kind,
                "classifiedAs": classified_as,
            }),
        );
        Ok(())
    }

    // ---- HTTP API / MCP tool endpoints ----

    pub(crate) async fn summary(&self) -> Result<BriefingsSummaryResponse, BriefingsOpError> {
        let store = self.require_persistence()?;
        let ctx = self.require_ctx()?;
        let config = store.load_config().await?;
        let active_preps = store.list_preps(Some("active"), ACTIVE_PREPS_LIMIT).await?;
        let total_preps_count = store.count_preps(None).await?;
        let recent_runs = store.list_runs(None, RECENT_RUNS_LIMIT).await?;
        let recent_signals = store.list_signals(RECENT_SIGNALS_LIMIT).await?;

        let now = ctx.clock().now();
        let (from, to) = prep_window(now);
        let upcoming_events = self
            .load_upcoming_events(ctx, from, to)
            .await
            .unwrap_or_default();
        let memory = self.load_memory_snapshot(ctx).await.unwrap_or_default();
        let report_view = self.build_report_digest_view(&config);

        Ok(BriefingsSummaryResponse {
            initialized: true,
            config,
            active_preps_count: active_preps.len(),
            total_preps_count,
            upcoming_meetings_count: upcoming_events.len(),
            pending_trials_count: memory.trials.len(),
            untriaged_candidates_count: memory.untriaged_candidates.len(),
            pending_facts_count: memory.pending_facts.len(),
            recent_runs_count: recent_runs.len(),
            signals_count: recent_signals.len(),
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
            signal_events_observed: self
                .inner
                .stats
                .signal_events_observed
                .load(Ordering::Relaxed),
            report_digest: report_view,
            active_preps,
            recent_runs,
            recent_signals,
        })
    }

    pub(crate) async fn list_runs(
        &self,
        query: BriefingsRunsQuery,
    ) -> Result<BriefingsRunsResponse, BriefingsOpError> {
        let store = self.require_persistence()?;
        let limit = query.limit.unwrap_or(25);
        let runs = store.list_runs(query.kind.as_deref(), limit).await?;
        Ok(BriefingsRunsResponse { runs })
    }

    pub(crate) async fn update_config(
        &self,
        req: BriefingsConfigUpdateRequest,
    ) -> Result<BriefingsConfigView, BriefingsOpError> {
        let store = self.require_persistence()?;
        if let Some(enabled) = req.meeting_prep_enabled {
            store.set_meeting_prep_enabled(enabled).await?;
        }
        if let Some(enabled) = req.nightly_review_enabled {
            store.set_nightly_review_enabled(enabled).await?;
        }
        if let Some(enabled) = req.report_digest_enabled {
            store.set_report_digest_enabled(enabled).await?;
        }
        if let Some(budget) = req.context_token_budget {
            store.set_context_token_budget(budget).await?;
        }
        let updated = store.load_config().await?;
        self.emit_event(
            "config_updated",
            serde_json::to_value(&updated).unwrap_or(Value::Null),
        );
        Ok(updated)
    }

    pub(crate) async fn generate_digest(
        &self,
        req: BriefingsDigestGenerateRequest,
    ) -> Result<BriefingsDigestResponse, BriefingsOpError> {
        let store = self.require_persistence()?;
        let ctx = self.require_ctx()?;
        let config = store.load_config().await?;
        let now = ctx.clock().now();
        let (from, to) = prep_window(now);
        let active_preps = store.list_preps(Some("active"), ACTIVE_PREPS_LIMIT).await?;
        let upcoming_events = self
            .load_upcoming_events(ctx, from, to)
            .await
            .unwrap_or_default();
        let open_tasks = ctx
            .task_reader()?
            .list_open_tasks(20)
            .await
            .unwrap_or_default();
        let room = RoomId::new(req.room_id.unwrap_or(1));
        let recent_turns = ctx
            .turn_reader()?
            .recent_messages(room, 12)
            .await
            .unwrap_or_default();
        let memory = self.load_memory_snapshot(ctx).await.unwrap_or_default();
        let report_snap = self.inner.report.snapshot();
        // What the brief can't check because a connection it reads through is out: it says so.
        let skipped = match ctx.outage_reader() {
            Ok(reader) => reader.skipped(req.kind.trim()).await.unwrap_or_default(),
            Err(_) => Vec::new(),
        };

        let (title, markdown) = render_digest(&DigestInputs {
            kind: req.kind.trim(),
            skipped: &skipped,
            now,
            zone: ctx.time_zone(),
            config: &config,
            active_preps: &active_preps,
            upcoming_events: &upcoming_events,
            open_tasks: &open_tasks,
            recent_turns: &recent_turns,
            memory: &memory,
            report: &report_snap,
        })
        .map_err(BriefingsOpError::BadRequest)?;

        let persist = req.persist.unwrap_or(true);
        let include_in_context = persist && req.include_in_context.unwrap_or(false);
        let generated_at = now.as_second();
        let run_id = if persist {
            let id = self.next_run_id(req.kind.trim());
            let run = BriefingsRunView {
                run_id: id.clone(),
                kind: req.kind.trim().to_owned(),
                status: "completed".to_owned(),
                title: title.clone(),
                summary: cut(&markdown, 600).to_owned(),
                room_id: Some(room.get()),
                task_id: None,
                include_in_context,
                created_at: generated_at,
            };
            store
                .save_run(
                    &run,
                    &json!({ "kind": req.kind.trim(), "includeInContext": include_in_context }),
                )
                .await?;
            self.emit_event(
                "digest_generated",
                json!({
                    "runId": id,
                    "kind": req.kind.trim(),
                    "title": title,
                    "includeInContext": include_in_context,
                }),
            );
            Some(id)
        } else {
            None
        };

        Ok(BriefingsDigestResponse {
            run_id,
            kind: req.kind.trim().to_owned(),
            title,
            markdown,
            persisted: persist,
            include_in_context,
            generated_at,
        })
    }

    pub(crate) async fn mutate_prep(
        &self,
        req: BriefingsPrepActionRequest,
    ) -> Result<BriefingsSummaryResponse, BriefingsOpError> {
        let store = self.require_persistence()?;
        let ctx = self.require_ctx()?;
        let now = ctx.clock().now();
        let now_secs = now.as_second();

        match req.action.trim() {
            "create" => {
                let title = req
                    .meeting_title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        BriefingsOpError::BadRequest(
                            "meetingTitle is required for action 'create'".to_owned(),
                        )
                    })?
                    .to_owned();
                let start = req.meeting_start.unwrap_or_else(|| now.to_string());
                let local_time = req
                    .local_time
                    .unwrap_or_else(|| format_local_time(&start, ctx.time_zone()));
                let dedup_key = req.dedup_key.unwrap_or_else(|| format!("{title}@{start}"));
                let event = MeetingEventInput {
                    title: title.clone(),
                    start: start.clone(),
                    kind: Some("meeting".to_owned()),
                    location: req.location.clone(),
                    people_text: req.people_count.map(|c| c.to_string()),
                    people_count: req.people_count,
                    notes: req.notes.clone(),
                };
                let prep = BriefingsPrepView {
                    dedup_key: dedup_key.clone(),
                    meeting_title: title,
                    meeting_start: start,
                    local_time: local_time.clone(),
                    location: req.location,
                    people_count: req.people_count,
                    task_id: req.task_id,
                    status: "active".to_owned(),
                    brief_text: format_prep_brief(&event, &local_time),
                    created_at: now_secs,
                    updated_at: now_secs,
                };
                store.upsert_prep(&prep).await?;
                self.emit_event("prep_created", json!({ "dedupKey": dedup_key }));
            }
            "complete" | "dismiss" => {
                let target_status = if req.action.trim() == "complete" {
                    "done"
                } else {
                    "dismissed"
                };
                let dedup_key = req
                    .dedup_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        BriefingsOpError::BadRequest(format!(
                            "dedupKey is required for action '{}'",
                            req.action.trim()
                        ))
                    })?;
                let Some(mut existing) = store.get_prep(dedup_key).await? else {
                    return Err(BriefingsOpError::NotFound(format!(
                        "meeting prep '{dedup_key}' not found"
                    )));
                };
                existing.status = target_status.to_owned();
                existing.updated_at = now_secs;
                store.upsert_prep(&existing).await?;
                self.emit_event(
                    "prep_updated",
                    json!({ "dedupKey": existing.dedup_key, "status": target_status }),
                );
            }
            other => {
                return Err(BriefingsOpError::BadRequest(format!(
                    "unsupported prep action '{other}'; expected create, complete, or dismiss"
                )));
            }
        }

        self.summary().await
    }

    async fn load_upcoming_events(
        &self,
        ctx: &PluginContext,
        from: jiff::Timestamp,
        to: jiff::Timestamp,
    ) -> Result<Vec<CalendarEventSummary>, PluginError> {
        let mut events = ctx.calendar_reader()?.events_starting(from, to).await?;
        events.retain(|ev| ev.kind.as_deref() != Some("focus") && !ev.all_day);
        Ok(events)
    }

    async fn load_memory_snapshot(
        &self,
        ctx: &PluginContext,
    ) -> Result<MemorySnapshot, PluginError> {
        ctx.memory_reader()?.snapshot().await
    }

    fn build_report_digest_view(&self, config: &BriefingsConfigView) -> BriefingsReportDigestView {
        let snap = self.inner.report.snapshot();
        if !config.report_digest_enabled {
            return BriefingsReportDigestView {
                total_noted: 0,
                total_suppressed: 0,
                unique_peers: 0,
                recent: Vec::new(),
            };
        }
        BriefingsReportDigestView {
            total_noted: snap.total_noted,
            total_suppressed: snap.total_suppressed,
            unique_peers: snap.unique_peers,
            recent: snap
                .recent
                .into_iter()
                .map(|hit| BriefingsReportHitView {
                    address: hit.address,
                    path: hit.path,
                    noted_at: hit.noted_at.as_second(),
                })
                .collect(),
        }
    }
}

fn classify_briefing_signal(event: &SignalEvent) -> Option<&'static str> {
    let source = event.source.to_ascii_lowercase();
    let kind = event.kind.to_ascii_lowercase();
    if source == "routine" || source == "wake:routine" || kind == "routine" {
        return Some("routine_trigger");
    }
    if source.starts_with("calendar") || kind == "calendar" || kind == "meeting" {
        return Some("calendar_trigger");
    }
    if source.starts_with("briefings")
        || matches!(
            kind.as_str(),
            "morning_brief" | "evening_wrap" | "briefing" | "digest" | "nightly_review"
        )
        || opensecond_core::briefs::is_review(&event.summary)
    {
        return Some("briefing_signal");
    }
    None
}
