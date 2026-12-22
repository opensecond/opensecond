//! Schedule-source item projection for watches, check-ins, and routines.

use futures_util::future::BoxFuture;
use opensecond_api as api;
use opensecond_api::scheduled::{ScheduledItem, ScheduledTask};
use opensecond_api::wake::{Checkin, Watch};
use opensecond_core::RoomId;
use opensecond_core::schedule::{every, next_routine, routine_name};
use opensecond_core::wake::{hour_minute, weekday_of};

use crate::service::RoutineService;

/// Minimal open task reference used to join running watches with tasks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenTaskRef {
    /// Numeric task id.
    pub id: i64,
    /// Optional runner identifier (`watch:<id>`).
    pub runner: Option<String>,
}

/// Check-in paired with the task ids referenced by its reason text.
#[derive(Clone, Debug)]
pub struct ScheduledCheckin {
    /// Underlying check-in record.
    pub checkin: Checkin,
    /// Task ids parsed from `checkin.why` (first is surfaced).
    pub task_ids: Vec<i64>,
}

/// Host data port supplying active watches, check-ins, and open tasks for the Scheduled page.
pub trait ScheduleSourcesData: std::fmt::Debug + Send + Sync {
    /// Returns active watches.
    fn watches(&self) -> BoxFuture<'_, Vec<Watch>>;

    /// Returns pending check-ins paired with parsed task ids.
    fn checkins(&self) -> BoxFuture<'_, Vec<ScheduledCheckin>>;

    /// Returns open task references.
    fn open_tasks(&self) -> BoxFuture<'_, Vec<OpenTaskRef>>;
}

/// Projects watches, check-ins, and routines into [`ScheduledItem`] records.
#[derive(Clone, Debug)]
pub struct AssistantSchedule<D> {
    data: D,
    routines: RoutineService,
}

impl<D: ScheduleSourcesData> AssistantSchedule<D> {
    /// Creates a schedule projector reading watches/check-ins/tasks from `data` and routines from
    /// `routines`.
    #[must_use]
    pub fn new(data: D, routines: RoutineService) -> Self {
        Self { data, routines }
    }

    /// Reads all scheduled items (watches, check-ins, and routines).
    pub async fn read(&self) -> Vec<ScheduledItem> {
        let mut items = self.watches().await;
        items.extend(self.checkins().await);
        items.extend(self.routines().await);
        items
    }

    async fn watches(&self) -> Vec<ScheduledItem> {
        let watches = self.data.watches().await;
        let open = self.data.open_tasks().await;
        let now = opensecond_plugin_sdk::timestamp_to_api(self.routines.now());
        watches
            .into_iter()
            .filter(|w| w.until.as_str() > now.as_str())
            .map(|watch| {
                let runner = format!("watch:{}", watch.id);
                let mut item = base_item(
                    runner.clone(),
                    "watch",
                    watch.title.clone().unwrap_or_else(|| watch.what.clone()),
                    watch.room.unwrap_or_else(main_room),
                );
                item.tasks = open
                    .iter()
                    .filter(|t| t.runner.as_deref() == Some(runner.as_str()))
                    .map(|t| stub_task(t.id))
                    .collect();
                item.next_at = Some(watch.next_at);
                item.repeat = Some(minutes(watch.every));
                item.note = Some(watch.note).filter(|note| !note.is_empty());
                item.note_at = watch.note_at;
                item.watch = Some(api::ids::WatchId::new(watch.id));
                item
            })
            .collect()
    }

    async fn checkins(&self) -> Vec<ScheduledItem> {
        self.data
            .checkins()
            .await
            .into_iter()
            .map(|entry| {
                let checkin = entry.checkin;
                let at = checkin.at.as_str().to_owned();
                let mut item = base_item(
                    format!("checkin:{at}"),
                    "checkin",
                    checkin.why,
                    checkin.room.unwrap_or_else(main_room),
                );
                item.next_at = Some(checkin.at);
                item.tasks = entry.task_ids.into_iter().take(1).map(stub_task).collect();
                item.checkin = Some(api::time::Timestamp::from(at));
                item
            })
            .collect()
    }

    async fn routines(&self) -> Vec<ScheduledItem> {
        let routines = match self.routines.routines().await {
            Ok(routines) => routines,
            Err(error) => {
                tracing::warn!(%error, "the routines can't be read");
                return Vec::new();
            }
        };
        let zone = self.routines.zone().clone();
        let here = zone.to_datetime(self.routines.now());
        let mut items = Vec::new();
        for routine in routines {
            let Some(at) = hour_minute(&routine.at) else {
                continue;
            };
            let day = routine.day.and_then(weekday_of);
            let next = next_routine(at, day, here);
            let mut item = base_item(
                format!(
                    "routine:{}:{}",
                    routine.day.map_or_else(String::new, |d| d.to_string()),
                    routine.at
                ),
                "routine",
                routine_name(&routine.what),
                main_room(),
            );
            item.next_at = zone
                .to_ambiguous_timestamp(next)
                .compatible()
                .ok()
                .map(opensecond_plugin_sdk::timestamp_to_api);
            item.repeat = Some(match day {
                None => format!("daily {}", routine.at),
                Some(day) => format!("weekly, {} {}", short_day(day), routine.at),
            });
            item.note = Some(routine.what.chars().take(240).collect());
            items.push(item);
        }
        items
    }
}

fn base_item(id: String, kind: &str, title: String, room: api::ids::RoomId) -> ScheduledItem {
    ScheduledItem {
        id,
        kind: kind.into(),
        title,
        next_at: None,
        repeat: None,
        room,
        note: None,
        note_at: None,
        tasks: Vec::new(),
        watch: None,
        checkin: None,
    }
}

fn main_room() -> api::ids::RoomId {
    api::ids::RoomId::new(RoomId::MAIN.get())
}

fn stub_task(id: i64) -> ScheduledTask {
    ScheduledTask {
        id: api::ids::TaskId::new(id),
        title: String::new(),
        status: "".into(),
    }
}

fn minutes(every_minutes: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a watch's period in minutes: positive and far inside u64's range"
    )]
    let whole = every_minutes.max(0.0).round() as u64;
    every(whole)
}

fn short_day(day: jiff::civil::Weekday) -> &'static str {
    use jiff::civil::Weekday;
    match day {
        Weekday::Monday => "Mon",
        Weekday::Tuesday => "Tue",
        Weekday::Wednesday => "Wed",
        Weekday::Thursday => "Thu",
        Weekday::Friday => "Fri",
        Weekday::Saturday => "Sat",
        Weekday::Sunday => "Sun",
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use jiff::tz::TimeZone;
    use opensecond_core::ManualClock;

    use super::*;
    use crate::service::Routine;
    use crate::storage::MemoryRoutineStorage;

    #[derive(Debug)]
    struct StaticData;

    impl ScheduleSourcesData for StaticData {
        fn watches(&self) -> BoxFuture<'_, Vec<Watch>> {
            Box::pin(async {
                vec![
                    Watch {
                        id: 7,
                        what: "Check deploys".to_owned(),
                        title: Some("Deploy watch".to_owned()),
                        thread: None,
                        every: 15.0,
                        until: api::time::Timestamp::from("2026-10-22T00:00:00.000Z".to_owned()),
                        next_at: api::time::Timestamp::from("2026-10-21T10:15:00.000Z".to_owned()),
                        note: "all green".to_owned(),
                        note_at: None,
                        fails: 0,
                        check_at: None,
                        room: None,
                    },
                    Watch {
                        id: 8,
                        what: "Expired".to_owned(),
                        title: None,
                        thread: None,
                        every: 5.0,
                        until: api::time::Timestamp::from("2026-10-20T00:00:00.000Z".to_owned()),
                        next_at: api::time::Timestamp::from("2026-10-20T00:00:00.000Z".to_owned()),
                        note: String::new(),
                        note_at: None,
                        fails: 0,
                        check_at: None,
                        room: None,
                    },
                ]
            })
        }

        fn checkins(&self) -> BoxFuture<'_, Vec<ScheduledCheckin>> {
            Box::pin(async {
                vec![ScheduledCheckin {
                    checkin: Checkin {
                        at: api::time::Timestamp::from("2026-10-21T12:00:00.000Z".to_owned()),
                        why: "Check release checklist".to_owned(),
                        room: None,
                    },
                    task_ids: vec![42],
                }]
            })
        }

        fn open_tasks(&self) -> BoxFuture<'_, Vec<OpenTaskRef>> {
            Box::pin(async {
                vec![OpenTaskRef {
                    id: 9,
                    runner: Some("watch:7".to_owned()),
                }]
            })
        }
    }

    #[tokio::test]
    async fn projects_active_watches_checkins_and_routines() {
        let storage = Arc::new(MemoryRoutineStorage::new());
        let clock = Arc::new(ManualClock::new("2026-10-21T10:00:00Z".parse().unwrap()));
        let svc = RoutineService::new(storage, clock, TimeZone::UTC);
        svc.set(
            Some(&[
                Routine {
                    at: "08:30".to_owned(),
                    what: "Morning brief.".to_owned(),
                    day: None,
                },
                Routine {
                    at: "20:00".to_owned(),
                    what: "Weekly review.".to_owned(),
                    day: Some(6),
                },
            ]),
            None,
        )
        .await
        .unwrap();

        let items = AssistantSchedule::new(StaticData, svc).read().await;
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].id, "watch:7");
        assert_eq!(items[0].tasks[0].id, api::ids::TaskId::new(9));
        assert_eq!(items[1].kind, "checkin".into());
        assert_eq!(items[1].tasks[0].id, api::ids::TaskId::new(42));
        assert_eq!(items[2].repeat.as_deref(), Some("daily 08:30"));
        assert_eq!(items[3].repeat.as_deref(), Some("weekly, Sat 20:00"));
    }
}
