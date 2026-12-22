//! Daily/weekly routines, quiet-hours policy, and morning-brief dispatch.

use std::sync::{Arc, OnceLock};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use opensecond_core::briefs::{self, DEFAULT_ROUTINES};
use opensecond_core::wake::{QuietHours, hour_minute, routine_due, weekday_of};
use opensecond_core::{Clock, RoomId};
use opensecond_plugin_sdk::{KernelEventPublisher, SignalEvent, SignalUrgency};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::storage::{
    RoutineRoomsReader, RoutineSignalSink, RoutineStorage, RoutineStorageError,
    RoutinesTelemetryStore,
};

/// Setting key storing the owner's routines.
pub const ROUTINES_KEY: &str = "routines";
/// Setting key storing the owner's quiet hours.
pub const QUIET_KEY: &str = "quiet";

/// A routine: at its time (`HH:MM`), on its weekday or every day, the assistant does `what`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Routine {
    /// Its time of day, `HH:MM`.
    pub at: String,
    /// What to do.
    pub what: String,
    /// Its weekday, 0 Sunday to 6 Saturday; none: every day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<u8>,
}

/// Quiet hours: from `from` up to `to` (`HH:MM`, possibly past midnight).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Quiet {
    /// When they start.
    pub from: String,
    /// When they end.
    pub to: String,
}

/// Keeps the routines and quiet hours, and says which routines are due.
#[derive(Clone, Debug)]
pub struct RoutineService {
    storage: Arc<dyn RoutineStorage>,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
    signals: Arc<OnceLock<Arc<dyn RoutineSignalSink>>>,
    telemetry: Arc<OnceLock<(RoutinesTelemetryStore, Option<KernelEventPublisher>)>>,
}

impl RoutineService {
    /// Creates a routine service backed by `storage`, reading local times in `zone`.
    #[must_use]
    pub fn new(storage: Arc<dyn RoutineStorage>, clock: Arc<dyn Clock>, zone: TimeZone) -> Self {
        Self {
            storage,
            clock,
            zone,
            signals: Arc::new(OnceLock::new()),
            telemetry: Arc::new(OnceLock::new()),
        }
    }

    /// Binds a signal sink so fired routines emit `on_signal_event`.
    pub fn use_signal_sink(&self, sink: Arc<dyn RoutineSignalSink>) {
        drop(self.signals.set(sink));
    }

    /// Attaches plugin-isolated telemetry storage and optional kernel event publisher.
    pub(crate) fn attach_telemetry(
        &self,
        store: RoutinesTelemetryStore,
        events: Option<KernelEventPublisher>,
    ) {
        drop(self.telemetry.set((store, events)));
    }

    /// Returns the owner's routines, or the default morning brief and evening wrap until set.
    ///
    /// # Errors
    ///
    /// [`RoutineStorageError`] when reading fails.
    pub async fn routines(&self) -> Result<Vec<Routine>, RoutineStorageError> {
        Ok(self.storage.get_routines().await?.unwrap_or_else(|| {
            DEFAULT_ROUTINES
                .iter()
                .map(|routine| Routine {
                    at: routine.at.to_owned(),
                    what: routine.what.to_owned(),
                    day: None,
                })
                .collect()
        }))
    }

    /// Returns the quiet hours, if set.
    ///
    /// # Errors
    ///
    /// [`RoutineStorageError`] when reading fails.
    pub async fn quiet(&self) -> Result<Option<Quiet>, RoutineStorageError> {
        self.storage.get_quiet().await
    }

    /// Replaces the routines and/or the quiet hours for the arguments provided.
    ///
    /// # Errors
    ///
    /// [`RoutineStorageError`] when persisting fails.
    pub async fn set(
        &self,
        routines: Option<&[Routine]>,
        quiet: Option<&Quiet>,
    ) -> Result<(), RoutineStorageError> {
        if let Some(routines) = routines {
            self.storage.set_routines(routines.to_vec()).await?;
        }
        if let Some(quiet) = quiet {
            self.storage.set_quiet(quiet.clone()).await?;
        }
        Ok(())
    }

    /// Updates a named boolean standing-wake switch setting.
    ///
    /// # Errors
    ///
    /// [`RoutineStorageError`] when persisting fails.
    pub async fn set_switch_key(&self, key: &str, on: bool) -> Result<(), RoutineStorageError> {
        self.storage.set_switch(key.to_owned(), on).await
    }

    /// Whether it is quiet hours right now. Unset or unparseable times return `false`.
    ///
    /// # Errors
    ///
    /// [`RoutineStorageError`] when reading fails.
    pub async fn is_quiet(&self) -> Result<bool, RoutineStorageError> {
        let Some(quiet) = self.quiet().await? else {
            return Ok(false);
        };
        let (Some(from), Some(to)) = (hour_minute(&quiet.from), hour_minute(&quiet.to)) else {
            return Ok(false);
        };
        let now = self.clock.now().to_zoned_datetime(self.zone.clone()).time();
        Ok(QuietHours { from, to }.contains(now))
    }

    /// Fires each due routine that has not already run today in Main (once per day and time);
    /// morning briefs carry recent room conversation and skipped-source lines. Returns count fired.
    ///
    /// # Errors
    ///
    /// [`RoutineStorageError`] when reading or persisting fails.
    pub async fn tick(&self, rooms: &dyn RoutineRoomsReader) -> Result<usize, RoutineStorageError> {
        let now = self.clock.now();
        let local = now.to_zoned_datetime(self.zone.clone());
        let today = local.date().to_string();
        let mut woke = 0;
        for routine in self.routines().await? {
            let Some(at) = hour_minute(&routine.at) else {
                continue;
            };
            let day = routine.day.and_then(weekday_of);
            if routine.day.is_some() && day.is_none() {
                continue;
            }
            if !routine_due(at, day, local.time(), local.weekday()) {
                continue;
            }
            let key = briefs::routine_key(&today, &routine.at);
            if self.storage.event_exists(&key).await? {
                continue;
            }
            let text = if briefs::is_morning_brief(&routine.what) {
                let since = now
                    .checked_sub(SignedDuration::from_hours(24))
                    .unwrap_or(now);
                let said = rooms.said_since(since).await?;
                let skipped = self.storage.skipped_morning_brief().await?;
                briefs::with_skipped(&briefs::brief_text(&routine.what, &said), &skipped)
            } else {
                routine.what.clone()
            };
            let signal_kind = if briefs::is_morning_brief(&routine.what) {
                "morning_brief"
            } else if briefs::is_review(&routine.what) {
                "evening_wrap"
            } else {
                "routine"
            };
            let summary = opensecond_core::message::preview(&routine.what, 240);
            if self
                .storage
                .add_routine_event(RoomId::MAIN, text, key.clone(), now)
                .await?
            {
                if let Some(sink) = self.signals.get() {
                    sink.emit_signal(SignalEvent {
                        id: key.clone(),
                        source: "routine".to_owned(),
                        kind: signal_kind.to_owned(),
                        room: Some(RoomId::MAIN),
                        actor: None,
                        timestamp: now,
                        urgency: SignalUrgency::Normal,
                        summary: summary.clone(),
                        payload: serde_json::json!({
                            "at": routine.at,
                            "day": routine.day,
                        }),
                    });
                }
                if let Some((store, events)) = self.telemetry.get() {
                    if let Err(err) = store
                        .record(
                            key,
                            signal_kind,
                            Some(routine.at.clone()),
                            Some(summary),
                            now.as_second(),
                        )
                        .await
                    {
                        tracing::debug!(%err, "failed to record routine telemetry");
                    }
                    if let Some(publisher) = events
                        && let Err(err) = publisher.publish(
                            "routine_fired",
                            serde_json::json!({
                                "kind": signal_kind,
                                "at": routine.at,
                                "day": routine.day,
                            }),
                        )
                    {
                        tracing::debug!(%err, "failed to publish routine_fired event");
                    }
                }
                woke += 1;
            }
        }
        Ok(woke)
    }

    /// The time zone local times are read in.
    #[must_use]
    pub fn zone(&self) -> &TimeZone {
        &self.zone
    }

    /// What the clock says.
    #[must_use]
    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, PoisonError};

    use opensecond_core::ManualClock;

    use super::*;
    use crate::storage::MemoryRoutineStorage;

    #[derive(Debug)]
    struct FixedRooms(String);

    impl RoutineRoomsReader for FixedRooms {
        fn said_since(
            &self,
            _since: Timestamp,
        ) -> BoxFuture<'_, Result<String, RoutineStorageError>> {
            let text = self.0.clone();
            Box::pin(async move { Ok(text) })
        }
    }

    #[derive(Debug, Default)]
    struct RecordingSink(Mutex<Vec<SignalEvent>>);

    impl RoutineSignalSink for RecordingSink {
        fn emit_signal(&self, event: SignalEvent) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(event);
        }
    }

    use futures_util::future::BoxFuture;

    #[tokio::test]
    async fn defaults_quiet_hours_and_once_per_day_tick() {
        let storage = Arc::new(MemoryRoutineStorage::new());
        let clock = Arc::new(ManualClock::new("2026-10-21T08:10:00Z".parse().unwrap()));
        let svc = RoutineService::new(storage.clone(), clock.clone(), TimeZone::UTC);
        let sink = Arc::new(RecordingSink::default());
        svc.use_signal_sink(sink.clone());

        let defaults = svc.routines().await.unwrap();
        assert_eq!(defaults.len(), 2);
        assert!(briefs::is_morning_brief(&defaults[0].what));

        svc.set(
            Some(&[
                Routine {
                    at: "08:00".to_owned(),
                    what: "Morning brief: quick check.".to_owned(),
                    day: None,
                },
                Routine {
                    at: "08:00".to_owned(),
                    what: "Weekly review".to_owned(),
                    day: Some(0),
                },
            ]),
            Some(&Quiet {
                from: "23:00".to_owned(),
                to: "07:00".to_owned(),
            }),
        )
        .await
        .unwrap();
        assert!(!svc.is_quiet().await.unwrap());
        clock.advance(SignedDuration::from_hours(16));
        assert!(svc.is_quiet().await.unwrap());

        clock.advance(SignedDuration::from_hours(8));
        storage.set_skipped(vec!["Skipped calendar check".to_owned()]);
        let rooms = FixedRooms("## Main\nOwner: Hello".to_owned());
        assert_eq!(svc.tick(&rooms).await.unwrap(), 1);
        assert_eq!(svc.tick(&rooms).await.unwrap(), 0);
        let events = storage.events();
        assert_eq!(events.len(), 1);
        assert!(events[0].1.contains("Owner: Hello"));
        assert!(events[0].1.contains("Skipped calendar check"));
        assert_eq!(sink.0.lock().unwrap().len(), 1);
        assert_eq!(sink.0.lock().unwrap()[0].kind, "morning_brief");
    }
}
