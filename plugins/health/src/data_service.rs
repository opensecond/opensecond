//! Owner health and screen-time ingestion service owned by [`crate::HealthPlugin`].

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use opensecond_api::health_data::Saved;
use opensecond_api::health_today::HealthToday;
use opensecond_api::time::Timestamp as WireTime;
use opensecond_core::Clock;
use opensecond_core::health_data::{STEPS_TARGET, WALK_MINUTES};
use opensecond_plugin_sdk::{HealthSyncSnapshot, timestamp_to_api};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::host::{HealthDataStorage, HealthStorageError, WalkTaskError, WalkTasks};
use crate::ingest::{
    HealthProject, NotSent, WalkDecision, build_health_today, extract_health_days,
    extract_not_sent_why, extract_screentime_days, extract_time_zone, format_day,
    format_health_days_tool_json, format_screentime_days_tool_json, phone_day_at, plan_walk_action,
    select_walk_targets, system_zone,
};
use crate::service::HealthPluginService;

const HEALTH_AT_KEY: &str = "healthAt";
const HEALTH_PHONE_KEY: &str = "healthPhone";
const HEALTH_TZ_KEY: &str = "healthTz";
const STEPS_KEY: &str = "stepsTarget";
const WALKS_KEY: &str = "healthWalks";
const SCREENTIME_AT_KEY: &str = "screentimeAt";

/// Why health or screen time could not be taken or read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HealthError {
    /// Storage failed.
    #[error("database error")]
    Storage(#[from] HealthStorageError),
    /// The tasks failed.
    #[error(transparent)]
    Tasks(#[from] WalkTaskError),
}

/// Dependencies required to construct [`HealthDataService`].
#[derive(Debug)]
pub struct HealthParts {
    /// Storage backend for health/screen-time rows, settings, and activity log.
    pub storage: Arc<dyn HealthDataStorage>,
    /// The walk tasks port.
    pub walks: Arc<dyn WalkTasks>,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
}

/// Health and screen-time runtime service owned by [`crate::HealthPlugin`].
#[derive(Clone, Debug)]
pub struct HealthDataService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    storage: Arc<dyn HealthDataStorage>,
    walks: Arc<dyn WalkTasks>,
    clock: Arc<dyn Clock>,
    zones: fn(&str) -> Option<TimeZone>,
    policy: HealthPluginService,
}

impl HealthDataService {
    /// Creates a standalone [`HealthDataService`] with default plugin policy.
    #[must_use]
    pub fn new(parts: HealthParts) -> Self {
        Self::with_policy(parts, HealthPluginService::new())
    }

    #[must_use]
    pub(crate) fn with_policy(parts: HealthParts, policy: HealthPluginService) -> Self {
        let HealthParts {
            storage,
            walks,
            clock,
        } = parts;
        Self {
            inner: Arc::new(Inner {
                storage,
                walks,
                clock,
                zones: system_zone,
                policy,
            }),
        }
    }

    async fn get_setting<T: DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, HealthStorageError> {
        let Some(value) = self.inner.storage.get_setting_json(key).await? else {
            return Ok(None);
        };
        serde_json::from_value(value)
            .map(Some)
            .map_err(|err| HealthStorageError(format!("invalid setting '{key}': {err}")))
    }

    async fn set_setting<T: Serialize>(
        &self,
        key: &str,
        value: &T,
    ) -> Result<(), HealthStorageError> {
        let json = serde_json::to_value(value)
            .map_err(|err| HealthStorageError(format!("cannot encode setting '{key}': {err}")))?;
        self.inner.storage.set_setting_json(key, json).await
    }

    /// Reads raw recent health days (backing the kernel `HealthReader`).
    ///
    /// # Errors
    ///
    /// [`HealthStorageError`].
    pub async fn raw_recent_health_days(
        &self,
        limit: u64,
    ) -> Result<Vec<Value>, HealthStorageError> {
        Ok(self
            .inner
            .storage
            .recent_health_days(limit)
            .await?
            .iter()
            .filter_map(|data| serde_json::from_str(data).ok())
            .collect())
    }

    /// Reads raw recent screen-time days (backing the kernel `HealthReader`).
    ///
    /// # Errors
    ///
    /// [`HealthStorageError`].
    pub async fn raw_recent_screentime_days(
        &self,
        days: i64,
    ) -> Result<Vec<Value>, HealthStorageError> {
        let today = TimeZone::UTC.to_datetime(self.inner.clock.now()).date();
        let from = today
            .checked_sub(jiff::Span::new().days(days))
            .unwrap_or(today);
        Ok(self
            .inner
            .storage
            .screentime_since(&format_day(from))
            .await?
            .iter()
            .filter_map(|data| serde_json::from_str(data).ok())
            .collect())
    }

    /// Reads non-empty sync metadata snapshot (backing the kernel `HealthReader`).
    ///
    /// # Errors
    ///
    /// [`HealthStorageError`].
    pub async fn sync_snapshot(&self) -> Result<HealthSyncSnapshot, HealthStorageError> {
        let health_at = self.health_at().await?.map(|t| t.as_str().to_owned());
        let screentime_at = self.screentime_at().await?.map(|t| t.as_str().to_owned());
        let time_zone: Option<String> = self.get_setting(HEALTH_TZ_KEY).await?;
        let steps_target = self.effective_steps_target().await?;
        let phone: Option<NotSent> = self.get_setting(HEALTH_PHONE_KEY).await?;
        let walks: BTreeMap<String, i64> = self.get_setting(WALKS_KEY).await?.unwrap_or_default();
        Ok(HealthSyncSnapshot {
            health_at,
            screentime_at,
            time_zone,
            steps_target,
            not_sent_why: phone.as_ref().map(|p| p.why.clone()),
            not_sent_at: phone.map(|p| p.at),
            logged_walk_days: walks.values().filter(|id| **id != 0).count(),
        })
    }

    async fn effective_steps_target(&self) -> Result<f64, HealthStorageError> {
        if self.inner.policy.is_initialized()
            && let Ok(Some(override_target)) = self.inner.policy.steps_target_override().await
        {
            return Ok(override_target);
        }
        Ok(self.get_setting(STEPS_KEY).await?.unwrap_or(STEPS_TARGET))
    }

    async fn zone(&self) -> Result<TimeZone, HealthStorageError> {
        let name: Option<String> = self.get_setting(HEALTH_TZ_KEY).await?;
        Ok(name
            .and_then(|name| (self.inner.zones)(&name))
            .unwrap_or(TimeZone::UTC))
    }

    async fn phone_day(&self, back: i64) -> Result<Date, HealthStorageError> {
        let zone = self.zone().await?;
        Ok(phone_day_at(&zone, self.inner.clock.now(), back))
    }

    async fn day(&self, date: &str) -> Result<Option<Value>, HealthStorageError> {
        Ok(self
            .inner
            .storage
            .health_day(date)
            .await?
            .and_then(|data| serde_json::from_str(&data).ok()))
    }

    /// Takes the phone's upload: each day with a `YYYY-MM-DD` date is kept (in place of what
    /// that day had); `why` (the phone sent no days) is kept until days come; `tz` becomes the
    /// phone's zone. Then a real walk closes its task. How many days were kept.
    ///
    /// # Errors
    ///
    /// [`HealthError`].
    pub async fn take_health(&self, body: &Value) -> Result<Saved, HealthError> {
        let now = self.inner.clock.now();
        let days = extract_health_days(body);
        let saved = u32::try_from(days.len()).unwrap_or(u32::MAX);
        let any = !days.is_empty();
        self.inner.storage.put_health_days(days, now).await?;
        let why_note = extract_not_sent_why(body);
        if let Some(why) = &why_note {
            let before: Option<NotSent> = self.get_setting(HEALTH_PHONE_KEY).await?;
            if before.is_none_or(|before| before.why != *why) {
                self.inner
                    .storage
                    .record_activity(format!("Health: the phone didn't send its days: {why}"))
                    .await?;
            }
            self.set_setting(
                HEALTH_PHONE_KEY,
                &NotSent {
                    why: why.clone(),
                    at: timestamp_to_api(now).as_str().to_owned(),
                },
            )
            .await?;
        }
        if any {
            self.set_setting(HEALTH_AT_KEY, &timestamp_to_api(now))
                .await?;
            self.inner.storage.remove_setting(HEALTH_PHONE_KEY).await?;
        }
        if let Some(tz) = extract_time_zone(body) {
            self.set_setting(HEALTH_TZ_KEY, &tz).await?;
        }
        self.walk_tick().await?;
        if self.inner.policy.is_initialized() {
            let today = self.now().await.ok();
            self.inner
                .policy
                .record_sync("apple_health", saved, why_note, today)
                .await;
        }
        Ok(Saved { ok: true, saved })
    }

    /// Takes the Mac helper's screen time: each entry with a `YYYY-MM-DD` date and a `device`
    /// is kept (in place of what that day and device had). How many were kept.
    ///
    /// # Errors
    ///
    /// [`HealthStorageError`].
    pub async fn take_screentime(&self, body: &Value) -> Result<Saved, HealthStorageError> {
        let now = self.inner.clock.now();
        let days = extract_screentime_days(body);
        let saved = u32::try_from(days.len()).unwrap_or(u32::MAX);
        self.inner.storage.put_screentime_days(days, now).await?;
        self.set_setting(SCREENTIME_AT_KEY, &timestamp_to_api(now))
            .await?;
        if self.inner.policy.is_initialized() {
            self.inner
                .policy
                .record_sync("screentime", saved, None, None)
                .await;
        }
        Ok(Saved { ok: true, saved })
    }

    /// When the phone last sent days.
    ///
    /// # Errors
    ///
    /// [`HealthStorageError`].
    pub async fn health_at(&self) -> Result<Option<WireTime>, HealthStorageError> {
        self.get_setting(HEALTH_AT_KEY).await
    }

    /// When the Mac last sent screen time.
    ///
    /// # Errors
    ///
    /// [`HealthStorageError`].
    pub async fn screentime_at(&self) -> Result<Option<WireTime>, HealthStorageError> {
        self.get_setting(SCREENTIME_AT_KEY).await
    }

    async fn walk_tasks(
        &self,
        project: Option<HealthProject>,
    ) -> Result<Vec<(i64, f64)>, HealthError> {
        let Some(project) = project else {
            return Ok(Vec::new());
        };
        Ok(select_walk_targets(
            self.inner.walks.open_tasks(project).await?,
        ))
    }

    /// Today's health for the state: the phone's day, its numbers, the steps target, and the
    /// walk tasks that get a bar.
    ///
    /// # Errors
    ///
    /// [`HealthError`].
    pub async fn now(&self) -> Result<HealthToday, HealthError> {
        let today = format_day(self.phone_day(0).await?);
        let data = self.day(&today).await?.unwrap_or_else(|| json!({}));
        let project = self.inner.walks.project().await?;
        let tasks = self.walk_tasks(project).await?;
        let steps_target = self.effective_steps_target().await?;
        let at = self.health_at().await?;
        Ok(build_health_today(
            today,
            &data,
            steps_target,
            at,
            project,
            tasks,
        ))
    }

    async fn walk_tick(&self) -> Result<(), HealthError> {
        let (auto_close, min_walk_minutes) = if self.inner.policy.is_initialized() {
            let cfg = self.inner.policy.config_snapshot();
            (cfg.auto_close_walk_tasks, cfg.min_walk_minutes)
        } else {
            (true, WALK_MINUTES)
        };
        if !auto_close {
            return Ok(());
        }
        let Some(project) = self.inner.walks.project().await? else {
            return Ok(());
        };
        let zone = self.zone().await?;
        let mut done: BTreeMap<String, i64> =
            self.get_setting(WALKS_KEY).await?.unwrap_or_default();
        for back in [1, 0] {
            let date = format_day(self.phone_day(back).await?);
            let stored = self.day(&date).await?.unwrap_or_else(|| json!({}));
            let open_targets = self.walk_tasks(Some(project)).await?;
            let Some(decision) = plan_walk_action(
                &date,
                &stored,
                &zone,
                min_walk_minutes,
                &open_targets,
                done.get(&date).copied(),
            ) else {
                continue;
            };
            let (id, action, evidence) = match decision {
                WalkDecision::Close {
                    task_id,
                    evidence,
                    done_at,
                } => {
                    self.inner
                        .walks
                        .close(task_id, evidence.clone(), done_at)
                        .await?;
                    (task_id, "closed", evidence)
                }
                WalkDecision::Log {
                    title,
                    evidence,
                    done_at,
                } => {
                    let id = self
                        .inner
                        .walks
                        .log(project, title, evidence.clone(), done_at)
                        .await?;
                    (id, "logged", evidence)
                }
            };
            done.insert(date.clone(), id);
            self.inner
                .storage
                .record_activity(format!("Health: {evidence} → task {id} done"))
                .await?;
            if self.inner.policy.is_initialized() {
                self.inner
                    .policy
                    .record_walk_closure(&date, id, action, &evidence)
                    .await;
            }
        }
        self.set_setting(WALKS_KEY, &done).await?;
        Ok(())
    }

    /// The `health` tool: the newest `days` days' summaries, newest first, when the phone last
    /// sent days, and why it last sent none.
    ///
    /// # Errors
    ///
    /// [`HealthStorageError`].
    pub async fn health_days(&self, days: u64) -> Result<Option<Value>, HealthStorageError> {
        let rows = self.raw_recent_health_days(days).await?;
        if rows.is_empty() {
            return Ok(None);
        }
        let last_sync = self.health_at().await?;
        let not_sent: Option<NotSent> = self.get_setting(HEALTH_PHONE_KEY).await?;
        Ok(format_health_days_tool_json(
            &rows,
            last_sync.as_ref(),
            not_sent.as_ref(),
        ))
    }

    /// The `screen_time` tool: the last `days` days (UTC), newest first and by device, and
    /// when the Mac last sent them.
    ///
    /// # Errors
    ///
    /// [`HealthStorageError`].
    pub async fn screentime_days(&self, days: i64) -> Result<Option<Value>, HealthStorageError> {
        let rows = self.raw_recent_screentime_days(days).await?;
        if rows.is_empty() {
            return Ok(None);
        }
        let last_sync = self.screentime_at().await?;
        Ok(format_screentime_days_tool_json(&rows, last_sync.as_ref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest;

    #[test]
    fn a_summary_reads_its_steps_exercise_and_workouts() {
        let day = ingest::parse_health_day(&json!({
            "date": "2026-10-12", "steps": 9120, "exerciseMin": "41",
            "workouts": [{ "type": "Walking", "min": 22, "at": "07:40" }, { "min": 5 }]
        }));
        assert_eq!(day.steps, Some(9120.0));
        assert_eq!(day.exercise_min, Some(41.0));
        assert_eq!(day.workouts[0].kind, "Walking");
        assert_eq!(day.workouts[1].kind, "undefined");
    }

    #[test]
    fn zone_names_and_walk_times() {
        assert!(ingest::is_zone_name("Europe/Paris"));
        assert!(ingest::is_zone_name("America/Argentina/Salta"));
        assert!(!ingest::is_zone_name("UTC"));
        assert!(!ingest::is_zone_name("/Paris"));
        let utc = TimeZone::UTC;
        assert_eq!(
            ingest::walk_done_at("2026-10-12", Some("07:40"), &utc).to_string(),
            "2026-10-12T07:40:00Z"
        );
        assert_eq!(
            ingest::walk_done_at("2026-10-12", None, &utc).to_string(),
            "2026-10-12T12:00:00Z"
        );
    }
}
