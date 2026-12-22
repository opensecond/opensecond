//! Meeting prep kernel shim delegating planning and tracking to `opensecond-plugin-briefings`.
//!
//! Every [`TICK`] the server looks at events starting between `FROM` and `TO` from now
//! ([`CalendarService::starting`]); each gets an assistant task once (`prepped` keeps the last
//! 100 events by title and start). Focus blocks are left out. The `meetingPrep` setting and the
//! Briefings plugin's `meetingPrepEnabled` switch both control whether it runs.

use std::sync::Arc;
use std::time::Duration;

use opensecond_core::Clock;
use opensecond_core::task::{Owner, Who};
use opensecond_db::{DbError, NewTask, SettingKey, SettingStore};
use opensecond_plugin_briefings::BriefingsPlugin;
use opensecond_plugin_briefings::meeting_prep::{
    MEETING_PREP_TICK, MeetingEventInput, plan_meeting_preps, prep_window,
};
use tokio_util::sync::CancellationToken;

use crate::services::calendar::{CalendarService, CalendarStorageError};
use crate::services::tasks::{TaskError, TaskService};

/// Whether meetings get a prep task; on unless set to `false`.
pub const MEETING_PREP: SettingKey<bool> = SettingKey::new("meetingPrep");
/// The events prepared, `title@start`, the newest last.
const PREPPED: SettingKey<Vec<String>> = SettingKey::new("prepped");
/// How often the calendar is looked at.
pub const TICK: Duration = MEETING_PREP_TICK;

/// Why a look failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PrepError {
    /// The database failed.
    #[error("database error")]
    Database(#[from] DbError),
    /// Calendar storage failed.
    #[error("calendar storage error: {0}")]
    Calendar(#[from] CalendarStorageError),
    /// The task couldn't be made.
    #[error("the prep task couldn't be made")]
    Task(#[from] TaskError),
}

/// Thin kernel shim preparing the owner for upcoming meetings via [`BriefingsPlugin`].
#[derive(Clone, Debug)]
pub struct MeetingPrep {
    calendar: CalendarService,
    tasks: TaskService,
    settings: SettingStore,
    clock: Arc<dyn Clock>,
    briefings: Option<BriefingsPlugin>,
}

impl MeetingPrep {
    /// Prep over the calendar, the tasks and the settings, at the time `clock` says.
    #[must_use]
    pub fn new(
        calendar: CalendarService,
        tasks: TaskService,
        settings: SettingStore,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            calendar,
            tasks,
            settings,
            clock,
            briefings: None,
        }
    }

    /// Attaches [`BriefingsPlugin`] so config overrides and dispatched prep state stay unified.
    #[must_use]
    pub fn with_briefings(mut self, briefings: BriefingsPlugin) -> Self {
        self.briefings = Some(briefings);
        self
    }

    /// Whether meeting prep is currently enabled.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn is_enabled(&self) -> Result<bool, DbError> {
        if let Some(briefings) = &self.briefings
            && briefings.is_initialized()
            && let Ok(Some(enabled)) = briefings.meeting_prep_enabled_override().await
        {
            return Ok(enabled);
        }
        self.settings.get_or(&MEETING_PREP, true).await
    }

    /// Turns meeting prep on or off, synchronizing both the kernel setting and plugin config.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn set_enabled(&self, on: bool) -> Result<(), DbError> {
        self.settings.set(&MEETING_PREP, &on).await?;
        if let Some(briefings) = &self.briefings
            && briefings.is_initialized()
            && let Err(error) = briefings.sync_meeting_prep_enabled(on).await
        {
            tracing::warn!(%error, "meeting prep: failed syncing toggle to briefings plugin");
        }
        Ok(())
    }

    /// One look: a prep task for each event starting in the window that has none yet. How
    /// many were made.
    ///
    /// # Errors
    ///
    /// [`PrepError`].
    pub async fn tick(&self) -> Result<usize, PrepError> {
        if !self.is_enabled().await? {
            return Ok(0);
        }
        let now = self.clock.now();
        let (from, to) = prep_window(now);
        let soon = self.calendar.starting(from, to).await?;
        if soon.is_empty() {
            return Ok(0);
        }

        let inputs: Vec<MeetingEventInput> =
            soon.iter().map(MeetingEventInput::from_json_map).collect();
        let prepped = self.settings.get_or(&PREPPED, Vec::new()).await?;
        let (plans, updated_prepped) = plan_meeting_preps(&inputs, &prepped, self.tasks.zone());
        if plans.is_empty() {
            return Ok(0);
        }

        self.settings.set(&PREPPED, &updated_prepped).await?;
        let mut made = 0;
        for plan in plans {
            let dispatch_guard = self
                .briefings
                .as_ref()
                .filter(|b| b.is_initialized())
                .map(|b| b.begin_meeting_prep_dispatch(&plan.task_title));
            let task = self
                .tasks
                .create(
                    NewTask {
                        title: plan.task_title.clone(),
                        body: Some(plan.task_body.clone()),
                        owner: Some(Owner::Assistant),
                        priority: Some(1),
                        ..NewTask::default()
                    },
                    Who::Assistant,
                )
                .await?;
            if let Some(briefings) = &self.briefings
                && briefings.is_initialized()
                && let Err(error) = briefings
                    .record_meeting_prep_dispatched(&plan, Some(task.id.get()))
                    .await
            {
                tracing::warn!(%error, "meeting prep: failed recording task in briefings plugin");
            }
            drop(dispatch_guard);
            made += 1;
        }
        Ok(made)
    }

    /// Looks every `every` until `stop`; a failed look is logged and the next one tries again.
    pub async fn keep_ticking(self, every: Duration, stop: CancellationToken) {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {}
            }
            if let Err(error) = self.tick().await {
                tracing::warn!(%error, "meeting prep: the calendar wasn't looked at");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use opensecond_plugin_briefings::meeting_prep::format_prep_brief;
    use serde_json::{Map, Value, json};

    use super::*;

    #[test]
    fn the_brief_says_where_and_with_how_many() {
        let Value::Object(event) =
            json!({ "location": "Room 2", "people": 3, "notes": "bring the plan" })
        else {
            return;
        };
        let mut with_title = event;
        with_title.insert("title".to_owned(), Value::String("Review".to_owned()));
        let text = format_prep_brief(&MeetingEventInput::from_json_map(&with_title), "10:00");
        assert!(text.starts_with(
            "The owner has \"Review\" at 10:00, Room 2, with 3 people. Notes: bring the plan \
             Prepare them"
        ));

        let mut plain = Map::new();
        plain.insert("title".to_owned(), Value::String("Call".to_owned()));
        let text = format_prep_brief(&MeetingEventInput::from_json_map(&plain), "09:30");
        assert!(text.starts_with("The owner has \"Call\" at 09:30. Prepare them"));
    }
}
