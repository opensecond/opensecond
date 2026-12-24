//! `set_routines`: the owner's daily routines and quiet hours.

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_plugin_sdk::{
    PluginError, PluginTool, PluginToolContext, PluginToolOutput, PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::RoutinesPluginState;
use crate::service::{Quiet, Routine};

const ROUTINES_SCOPES: &[ToolScope] = &[ToolScope::Room];

pub(crate) fn register(
    registry: &mut PluginToolRegistrar<'_>,
    state: &RoutinesPluginState,
) -> Result<(), PluginError> {
    registry.register(ROUTINES_SCOPES, SetRoutinesTool(state.clone()))
}

/// Changes the routines and/or the quiet hours.
#[derive(Clone, Debug)]
struct SetRoutinesTool(RoutinesPluginState);

/// `set_routines`' arguments.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct SetRoutinesArgs {
    /// The routines, in place of the ones there are.
    #[garde(dive)]
    routines: Option<Vec<RoutineArg>>,
    /// The quiet hours.
    #[garde(dive)]
    quiet: Option<QuietArg>,
    /// Whether new messages in the owner's chats wake you (on until turned off).
    #[garde(skip)]
    news: Option<bool>,
    /// Whether you get a task to prepare the owner about an hour before each meeting (on
    /// until turned off).
    #[garde(skip)]
    meeting_prep: Option<bool>,
}

/// A routine: at `at` (`HH:MM`, server time), every day or on one weekday, what to do.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct RoutineArg {
    /// `HH:MM`.
    #[garde(custom(hour_minute))]
    #[schema(pattern = r"^\d\d:\d\d$")]
    at: String,
    /// What to do then.
    #[garde(length(min = 1, max = 4000))]
    what: String,
    /// Its weekday, 0 Sunday to 6 Saturday, for a weekly routine; left out: every day.
    #[garde(range(max = 6))]
    day: Option<u8>,
}

/// Quiet hours, `HH:MM` to `HH:MM`.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct QuietArg {
    /// When they start.
    #[garde(custom(hour_minute))]
    #[schema(pattern = r"^\d\d:\d\d$")]
    from: String,
    /// When they end.
    #[garde(custom(hour_minute))]
    #[schema(pattern = r"^\d\d:\d\d$")]
    to: String,
}

/// `HH:MM`, a time of day.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde hands a custom rule its context by reference"
)]
fn hour_minute(value: &str, (): &()) -> garde::Result {
    opensecond_core::wake::hour_minute(value)
        .map(drop)
        .ok_or_else(|| garde::Error::new("not a time of day as HH:MM"))
}

impl PluginTool for SetRoutinesTool {
    type Args = SetRoutinesArgs;

    fn name(&self) -> &'static str {
        "set_routines"
    }

    fn description(&self) -> &'static str {
        "Change the owner's routines (each: at \"HH:MM\" server time, what to do, and day 0-6 \
         (Sunday to Saturday) for a weekly one) and/or quiet hours, and turn off or on the wakes \
         for new messages (news) and meeting prep (meeting_prep), when they ask."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let service = self
                .0
                .service()
                .ok_or_else(|| PluginError::Internal("routines service not bound".to_owned()))?;
            let routines: Option<Vec<Routine>> = args.routines.map(|list| {
                list.into_iter()
                    .map(|routine| Routine {
                        at: routine.at,
                        what: routine.what,
                        day: routine.day,
                    })
                    .collect()
            });
            let quiet = args.quiet.map(|quiet| Quiet {
                from: quiet.from,
                to: quiet.to,
            });
            service
                .set(routines.as_deref(), quiet.as_ref())
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            if let Some(control) = self.0.control() {
                if let Some(on) = args.news {
                    control
                        .set_news_wakes(on)
                        .await
                        .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
                }
                if let Some(on) = args.meeting_prep {
                    control
                        .set_meeting_prep(on)
                        .await
                        .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
                }
                control
                    .record_activity("Routines updated".to_owned())
                    .await
                    .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            }
            Ok(PluginToolOutput::text("Saved."))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};

    use jiff::tz::TimeZone;
    use opensecond_core::{ManualClock, RoomId};
    use serde_json::json;

    use super::*;
    use crate::ROUTINES_MANIFEST;
    use crate::service::RoutineService;
    use crate::storage::{MemoryRoutineStorage, RoutineControlBridge, RoutineStorageError};

    #[derive(Debug, Default)]
    struct MockControl {
        news: Mutex<Option<bool>>,
        meeting_prep: Mutex<Option<bool>>,
        notes: Mutex<Vec<String>>,
    }

    impl RoutineControlBridge for MockControl {
        fn set_news_wakes(&self, on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
            Box::pin(async move {
                *self.news.lock().unwrap_or_else(PoisonError::into_inner) = Some(on);
                Ok(())
            })
        }

        fn set_meeting_prep(&self, on: bool) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
            Box::pin(async move {
                *self
                    .meeting_prep
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(on);
                Ok(())
            })
        }

        fn record_activity(&self, note: String) -> BoxFuture<'_, Result<(), RoutineStorageError>> {
            Box::pin(async move {
                self.notes
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(note);
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn validates_times_and_updates_routines_and_switches() {
        let state = RoutinesPluginState::default();
        let storage = Arc::new(MemoryRoutineStorage::new());
        let clock = Arc::new(ManualClock::new("2026-10-21T10:00:00Z".parse().unwrap()));
        let svc = RoutineService::new(storage, clock, TimeZone::UTC);
        let control = Arc::new(MockControl::default());
        state.bind_service(svc.clone());
        state.bind_control(control.clone());

        let mut registrar = PluginToolRegistrar::new(&ROUTINES_MANIFEST);
        register(&mut registrar, &state).unwrap();
        let registered = registrar.into_tools();
        assert_eq!(registered.len(), 1);
        let tool = &registered[0].tool;

        let ctx = PluginToolContext {
            room: RoomId::MAIN,
            worker: None,
            session: None,
            runner: false,
            hut: None,
            inbound_space: None,
            actor_agent_id: None,
        };

        let saved = tool
            .call(
                &ctx,
                json!({
                    "routines": [
                        { "at": "07:15", "what": "Morning brief." },
                        { "at": "20:00", "what": "Weekly review.", "day": 6 }
                    ],
                    "quiet": { "from": "23:00", "to": "07:00" },
                    "news": false,
                    "meeting_prep": true
                }),
            )
            .await
            .unwrap();
        assert_eq!(saved.content[0].as_text(), Some("Saved."));
        assert_eq!(svc.routines().await.unwrap().len(), 2);
        assert_eq!(svc.quiet().await.unwrap().unwrap().from, "23:00");
        assert_eq!(*control.news.lock().unwrap(), Some(false));
        assert_eq!(*control.meeting_prep.lock().unwrap(), Some(true));
        assert_eq!(
            control.notes.lock().unwrap().as_slice(),
            ["Routines updated"]
        );

        assert!(
            tool.call(
                &ctx,
                json!({ "routines": [{ "at": "7:15", "what": "Bad time" }] })
            )
            .await
            .is_err()
        );
        assert!(
            tool.call(
                &ctx,
                json!({ "routines": [{ "at": "08:00", "what": "Bad day", "day": 7 }] })
            )
            .await
            .is_err()
        );
    }
}
