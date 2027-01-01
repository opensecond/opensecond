//! Kernel host adapter bridging `opensecond-plugin-briefings`'s [`MeetingPrep`] to
//! `SettingStore`, `CalendarService`, and Core bounded thread rooms.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_core::agents::AgentId;
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::task::ThreadAssignee;
use opensecond_core::{Clock, RoomId};
use opensecond_db::{MessageStore, NewBoundedThread, RoomStore, SettingKey, SettingStore};
use opensecond_plugin_briefings::BriefingsPlugin;
pub use opensecond_plugin_briefings::{
    BriefingsHostError, MEETING_PREP_KEY, MeetingPrep, MeetingPrepHost, PrepError, TICK,
};
use opensecond_plugin_calendar::CalendarPlugin;
use serde_json::{Map, Value};

/// Whether meetings get a prep thread; on unless set to `false`.
pub const MEETING_PREP: SettingKey<bool> = SettingKey::new(MEETING_PREP_KEY);
const PREPPED: SettingKey<Vec<String>> = SettingKey::new("prepped");

/// Builds a [`MeetingPrep`] service backed by kernel stores and bound to `briefings` when present.
#[must_use]
pub fn build_meeting_prep(
    calendar: Option<CalendarPlugin>,
    rooms: RoomStore,
    messages: MessageStore,
    settings: SettingStore,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
    briefings: Option<&BriefingsPlugin>,
) -> MeetingPrep {
    let host: Arc<dyn MeetingPrepHost> = Arc::new(KernelMeetingPrepHost {
        calendar,
        rooms,
        messages,
        settings,
        clock: Arc::clone(&clock),
        zone,
    });
    match briefings {
        Some(plugin) => plugin.build_meeting_prep(host, clock),
        None => MeetingPrep::new(host, clock),
    }
}

#[derive(Clone, Debug)]
struct KernelMeetingPrepHost {
    calendar: Option<CalendarPlugin>,
    rooms: RoomStore,
    messages: MessageStore,
    settings: SettingStore,
    clock: Arc<dyn Clock>,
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
            let Some(service) = self.calendar.as_ref().and_then(CalendarPlugin::service) else {
                return Ok(Vec::new());
            };
            service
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
            let now = self.clock.now();
            let room = self
                .rooms
                .create_bounded_thread(
                    NewBoundedThread {
                        parent: RoomId::MAIN,
                        anchor: None,
                        name: title,
                        assignee: ThreadAssignee::Agent(AgentId::MAIN),
                        root_thread_id: None,
                    },
                    now,
                )
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))?;
            if !body.trim().is_empty()
                && let Err(error) = self
                    .messages
                    .append(
                        NewMessage {
                            room: room.id,
                            author: Author::Event,
                            text: body,
                            reply_to: None,
                        },
                        now,
                    )
                    .await
            {
                tracing::warn!(room = %room.id, %error, "could not append meeting prep body message");
            }
            Ok(room.id.get())
        })
    }
}
