//! Kernel host adapter bridging `opensecond-plugin-briefings`'s [`MeetingPrep`] to
//! `SettingStore`, `CalendarService`, and `TaskService`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_core::Clock;
use opensecond_core::task::{Owner, Who};
use opensecond_db::{NewTask, SettingKey, SettingStore};
use opensecond_plugin_briefings::BriefingsPlugin;
pub use opensecond_plugin_briefings::{
    BriefingsHostError, MEETING_PREP_KEY, MeetingPrep, MeetingPrepHost, PrepError, TICK,
};
use serde_json::{Map, Value};

use crate::services::calendar::CalendarService;
use crate::services::tasks::TaskService;

/// Whether meetings get a prep task; on unless set to `false`.
pub const MEETING_PREP: SettingKey<bool> = SettingKey::new(MEETING_PREP_KEY);
const PREPPED: SettingKey<Vec<String>> = SettingKey::new("prepped");

/// Builds a [`MeetingPrep`] service backed by kernel stores and bound to `briefings` when present.
#[must_use]
pub fn build_meeting_prep(
    calendar: CalendarService,
    tasks: TaskService,
    settings: SettingStore,
    clock: Arc<dyn Clock>,
    briefings: Option<&BriefingsPlugin>,
) -> MeetingPrep {
    let zone = tasks.zone().clone();
    let host: Arc<dyn MeetingPrepHost> = Arc::new(KernelMeetingPrepHost {
        calendar,
        tasks,
        settings,
        zone,
    });
    match briefings {
        Some(plugin) => plugin.build_meeting_prep(host, clock),
        None => MeetingPrep::new(host, clock),
    }
}

#[derive(Clone, Debug)]
struct KernelMeetingPrepHost {
    calendar: CalendarService,
    tasks: TaskService,
    settings: SettingStore,
    zone: TimeZone,
}

impl MeetingPrepHost for KernelMeetingPrepHost {
    fn get_bool<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<bool>, BriefingsHostError>> {
        let key: SettingKey<bool> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .get(&key)
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn set_bool<'a>(
        &'a self,
        key: &'a str,
        value: bool,
    ) -> BoxFuture<'a, Result<(), BriefingsHostError>> {
        let key: SettingKey<bool> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .set(&key, &value)
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn get_prepped(&self) -> BoxFuture<'_, Result<Vec<String>, BriefingsHostError>> {
        Box::pin(async move {
            self.settings
                .get_or(&PREPPED, Vec::new())
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn set_prepped(&self, prepped: Vec<String>) -> BoxFuture<'_, Result<(), BriefingsHostError>> {
        Box::pin(async move {
            self.settings
                .set(&PREPPED, &prepped)
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn calendar_starting(
        &self,
        from: Timestamp,
        to: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Map<String, Value>>, BriefingsHostError>> {
        Box::pin(async move {
            self.calendar
                .starting(from, to)
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn zone(&self) -> &TimeZone {
        &self.zone
    }

    fn create_prep_task(
        &self,
        title: String,
        body: String,
    ) -> BoxFuture<'_, Result<i64, BriefingsHostError>> {
        Box::pin(async move {
            let task = self
                .tasks
                .create(
                    NewTask {
                        title,
                        body: Some(body),
                        owner: Some(Owner::Assistant),
                        priority: Some(1),
                        ..NewTask::default()
                    },
                    Who::Assistant,
                )
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))?;
            Ok(task.id.get())
        })
    }
}
