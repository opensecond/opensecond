//! The wake rule, per room: the server notices (events, check-ins coming due, watches'
//! reminders, routines), and the assistant decides. A room's waiting events are batched into
//! one turn of at most ten ([`opensecond_core::wake`]); a room in a turn is left until it ends, so
//! one room's busy turn never holds back another's news. Each room has its own hourly ceiling of
//! wakes, under one for every room together, so one room's busy hour never holds back another's
//! news either; the rooms whose news waits longest wake first, and a room a ceiling holds back is
//! logged once per stretch. A wake whose turn can't start puts the events it read back, to wait
//! for the next one. A busy room's events aren't left behind the owner's words either: the
//! owner's next turn there takes them ([`TalkService`]), each event read once whichever comes
//! first. Paused (the `on` setting off), or
//! with nothing to think with (no agent CLI, no provider it runs on, or a CLI that said it
//! isn't logged in), nothing wakes, and what is due waits.
//!
//! Check-ins (`wake_me_at`) and watches are kept as settings (`checkins`, `watches`,
//! `watchSeq`), so they survive a restart and import as they are.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use opensecond_api::wake::{Checkin, Watch};
use opensecond_core::event::{Event, NewEvent};
use opensecond_core::room_target::{
    ResolvedTarget, UNATTENDED_NOTIFY_AFTER, unattended_waiting_event,
};
use opensecond_core::wake::{
    ASK_LINE, Ceiling, MAX_GATE_HOLD, PER_WAKE, WakeBudget, event_line, wakes_now,
};
use opensecond_core::{Clock, EventId, RoomId};
use opensecond_db::{DbError, EventStore, RoomStore, SettingKey, SettingStore};
use opensecond_plugin_sdk::{WakeGateAction, WakeGateEvent, WakeGateInput, WakePostedEvent};
use tokio_util::sync::CancellationToken;

use crate::convert::{room_from_api, room_to_api, timestamp_to_api};
use crate::services::activity::ActivityLog;
use crate::services::room_target::RoomTargetService;
use crate::services::rooms::RoomsService;
use crate::services::routines::RoutineService;
use crate::services::talk::{TalkError, TalkService};
use crate::services::threads::ThreadService;

/// Whether the assistant is on (not paused); on until switched off.
const ON: SettingKey<bool> = SettingKey::new("on");
/// The check-ins, soonest first.
const CHECKINS: SettingKey<Vec<Checkin>> = SettingKey::new("checkins");
/// The watches, by number.
const WATCHES: SettingKey<Vec<Watch>> = SettingKey::new("watches");
/// The last watch's number.
const WATCH_SEQ: SettingKey<i64> = SettingKey::new("watchSeq");

/// Check-ins kept at most for each room (its soonest), so one room's can't push out another's.
pub const MAX_CHECKINS: usize = 20;

/// How often the server looks for what should wake the assistant.
pub const TICK_EVERY: Duration = Duration::from_secs(30);

/// Whose check-ins and watches a change reaches: every room's (the owner's rooms), or one
/// room's (a configured agent's room, which reaches only what it scheduled itself).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WakeScope {
    /// Every room's.
    Every,
    /// Only what this room scheduled.
    Room(RoomId),
}

impl WakeScope {
    /// Whether it reaches a check-in or watch scheduled by `room` (as stored: none for Main).
    #[must_use]
    pub fn reaches(self, room: Option<opensecond_api::ids::RoomId>) -> bool {
        match self {
            Self::Every => true,
            Self::Room(own) => room.map_or(RoomId::MAIN, room_from_api) == own,
        }
    }
}

/// Why the wake rule could not be applied.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WakeError {
    /// No watch has this number.
    #[error("no watch {0}")]
    NoWatch(i64),
    /// The database failed.
    #[error("database error")]
    Database(#[from] DbError),
    /// A room's turn could not start.
    #[error("a turn could not start")]
    Talk(#[from] TalkError),
    /// The coding threads could not be looked at.
    #[error("the coding threads could not be looked at")]
    Threads(#[source] crate::services::threads::ThreadError),
    /// The routine service failed.
    #[error("routines failed: {0}")]
    Routines(#[from] crate::services::routines::RoutineStorageError),
}

/// A new watch: what to keep an eye on, how often, for how long.
#[derive(Clone, Debug)]
pub struct NewWatch {
    /// A few plain words for the app.
    pub title: String,
    /// The coding thread it watches, if one.
    pub thread: Option<String>,
    /// What to look at and what counts as news.
    pub what: String,
    /// Minutes between reminders.
    pub every_minutes: f64,
    /// Hours it lasts.
    pub hours: f64,
    /// What is seen now.
    pub note: String,
}

/// Keeps the check-ins and watches, and wakes rooms.
#[derive(Clone, Debug)]
pub struct WakeService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    settings: SettingStore,
    events: EventStore,
    rooms: RoomStore,
    talk: TalkService,
    threads: ThreadService,
    routines: RoutineService,
    room_service: RoomsService,
    activity: ActivityLog,
    clock: Arc<dyn Clock>,
    budget: Mutex<WakeBudget>,
    /// The rooms an hourly ceiling holds back now: since when, and which ceiling.
    held: Mutex<HashMap<RoomId, (Timestamp, Ceiling)>>,
    targets: OnceLock<RoomTargetService>,
    hooks: OnceLock<crate::plugins::HookBus>,
    offline_since: Mutex<HashMap<RoomId, (Timestamp, bool)>>,
    /// One change of the check-ins or the watches at a time (each is read, changed, written).
    writing: tokio::sync::Mutex<()>,
}

/// What the wake service is built from.
#[derive(Debug)]
pub struct WakeParts {
    /// The settings, where check-ins, watches and the switch are kept.
    pub settings: SettingStore,
    /// The events.
    pub events: EventStore,
    /// The rooms.
    pub rooms: RoomStore,
    /// The turns.
    pub talk: TalkService,
    /// The coding threads a watch may be on.
    pub threads: ThreadService,
    /// The routines.
    pub routines: RoutineService,
    /// The rooms as the assistant sees them.
    pub room_service: RoomsService,
    /// The activity log.
    pub activity: ActivityLog,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
}

impl WakeService {
    /// A service from its parts.
    #[must_use]
    pub fn new(parts: WakeParts) -> Self {
        let WakeParts {
            settings,
            events,
            rooms,
            talk,
            threads,
            routines,
            room_service,
            activity,
            clock,
        } = parts;
        Self {
            inner: Arc::new(Inner {
                settings,
                events,
                rooms,
                talk,
                threads,
                routines,
                room_service,
                activity,
                clock,
                budget: Mutex::default(),
                held: Mutex::default(),
                targets: OnceLock::new(),
                hooks: OnceLock::new(),
                offline_since: Mutex::default(),
                writing: tokio::sync::Mutex::new(()),
            }),
        }
    }

    /// Binds [`RoomTargetService`] so offline-hut rooms keep unattended events waiting instead of
    /// falling back to the server.
    pub fn use_targets(&self, targets: RoomTargetService) {
        drop(self.inner.targets.set(targets));
    }

    /// Binds [`crate::plugins::HookBus`] so inbound wake events invoke `on_signal_event`.
    pub fn use_hooks(&self, hooks: crate::plugins::HookBus) {
        drop(self.inner.hooks.set(hooks));
    }

    /// Wakes `room` immediately if its pending events qualify (e.g. after its hut returns online).
    ///
    /// # Errors
    ///
    /// [`WakeError`] on DB or talk errors.
    pub async fn nudge(&self, room: RoomId) -> Result<(), WakeError> {
        self.wake_room(room).await
    }

    fn now(&self) -> Timestamp {
        self.inner.clock.now()
    }

    // ---- The switch ----

    /// Whether the assistant is on.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn is_on(&self) -> Result<bool, DbError> {
        self.inner.settings.get_or(&ON, true).await
    }

    /// Switches the assistant on or off. Off, what it is doing now stops in every room, and
    /// nothing wakes it until it is on again.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn set_on(&self, on: bool) -> Result<(), DbError> {
        self.inner.settings.set(&ON, &on).await?;
        if !on {
            self.inner.talk.stop_all();
        }
        self.inner
            .activity
            .note(if on {
                "The owner turned the assistant on"
            } else {
                "The owner paused the assistant"
            })
            .await
    }

    /// Events waiting to be read, every room's.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn pending(&self) -> Result<u64, DbError> {
        self.inner.events.count_waiting().await
    }

    /// Tells `room`'s assistant `text` (a program's note, kind `kind`): an event it reads at
    /// its next wake.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn event(&self, room: RoomId, kind: &str, text: &str) -> Result<(), DbError> {
        let now = self.now();
        self.inner
            .events
            .add(NewEvent::new(room, kind, text), now)
            .await?;
        if let Some(hooks) = self.inner.hooks.get() {
            let urgency = match kind {
                "important" | "urgent" | "alarm" => opensecond_plugin_sdk::SignalUrgency::High,
                _ => opensecond_plugin_sdk::SignalUrgency::Normal,
            };
            hooks.on_signal_event(opensecond_plugin_sdk::SignalEvent {
                id: format!("wake:{}:{now}", room.get()),
                source: format!("wake:{kind}"),
                kind: kind.to_owned(),
                room: Some(room),
                actor: None,
                timestamp: now,
                urgency,
                summary: opensecond_core::message::preview(text, 240),
                payload: serde_json::json!({ "room": room.get(), "kind": kind }),
            });
        }
        Ok(())
    }

    // ---- Check-ins ----

    /// The check-ins, soonest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn checkins(&self) -> Result<Vec<Checkin>, DbError> {
        Ok(self
            .inner
            .settings
            .get(&CHECKINS)
            .await?
            .unwrap_or_default())
    }

    /// Schedules a check-in in `room` `minutes` from now (one at least) with `why`; its time.
    /// Only each room's [`MAX_CHECKINS`] soonest are kept.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn wake_me_at(
        &self,
        minutes: u32,
        why: &str,
        room: RoomId,
    ) -> Result<opensecond_api::time::Timestamp, DbError> {
        let _writing = self.inner.writing.lock().await;
        let at = self
            .now()
            .checked_add(SignedDuration::from_mins(i64::from(minutes.max(1))))
            .unwrap_or_else(|_| self.now());
        let at = timestamp_to_api(at);
        let mut checkins = self.checkins().await?;
        checkins.push(Checkin {
            at: at.clone(),
            why: why.to_owned(),
            room: (room != RoomId::MAIN).then(|| room_to_api(room)),
        });
        checkins.sort_by(|a, b| a.at.cmp(&b.at));
        let mut kept = HashMap::new();
        checkins.retain(|checkin| {
            let count = kept.entry(checkin.room).or_insert(0_usize);
            *count += 1;
            *count <= MAX_CHECKINS
        });
        self.inner.settings.set(&CHECKINS, &checkins).await?;
        self.inner
            .activity
            .note(format!("Scheduled a check-in: {why}"))
            .await?;
        Ok(at)
    }

    /// Cancels the check-ins at `at` that `scope` reaches; whether there was one. Another
    /// room's at the same time stay when `scope` is one room.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn cancel_checkin(&self, at: &str, scope: WakeScope) -> Result<bool, DbError> {
        let _writing = self.inner.writing.lock().await;
        let mut checkins = self.checkins().await?;
        let before = checkins.len();
        checkins.retain(|checkin| checkin.at.as_str() != at || !scope.reaches(checkin.room));
        if checkins.len() == before {
            return Ok(false);
        }
        self.inner.settings.set(&CHECKINS, &checkins).await?;
        Ok(true)
    }

    // ---- Watches ----

    /// The watches, by number.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn watches(&self) -> Result<Vec<Watch>, DbError> {
        Ok(self.inner.settings.get(&WATCHES).await?.unwrap_or_default())
    }

    async fn save_watches(&self, mut watches: Vec<Watch>) -> Result<(), DbError> {
        watches.sort_by_key(|watch| watch.id);
        self.inner.settings.set(&WATCHES, &watches).await
    }

    /// Starts a watch in `room`; its number.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn add_watch(&self, new: NewWatch, room: RoomId) -> Result<i64, DbError> {
        let _writing = self.inner.writing.lock().await;
        let id = self.inner.settings.get_or(&WATCH_SEQ, 0).await? + 1;
        self.inner.settings.set(&WATCH_SEQ, &id).await?;
        let now = self.now();
        let after = |minutes: f64| {
            let millis = (minutes * 60_000.0).round();
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the tool bounds the minutes to a week and the hours to 168"
            )]
            let millis = millis as i64;
            timestamp_to_api(
                now.checked_add(SignedDuration::from_millis(millis))
                    .unwrap_or(now),
            )
        };
        let mut watches = self.watches().await?;
        watches.push(Watch {
            id,
            title: Some(new.title.clone()),
            thread: new.thread,
            what: new.what,
            every: new.every_minutes,
            until: after(new.hours * 60.0),
            next_at: after(new.every_minutes),
            note_at: (!new.note.is_empty()).then(|| timestamp_to_api(now)),
            note: new.note,
            fails: 0,
            room: (room != RoomId::MAIN).then(|| room_to_api(room)),
            check_at: None,
        });
        self.save_watches(watches).await?;
        self.inner
            .activity
            .note(format!("Started watching {}", new.title))
            .await?;
        Ok(id)
    }

    /// Notes what watch `id` last saw, when `scope` reaches it.
    ///
    /// # Errors
    ///
    /// [`WakeError::NoWatch`] (also for a watch `scope` doesn't reach) and
    /// [`WakeError::Database`].
    pub async fn note_watch(&self, id: i64, note: &str, scope: WakeScope) -> Result<(), WakeError> {
        let _writing = self.inner.writing.lock().await;
        let mut watches = self.watches().await?;
        let watch = watches
            .iter_mut()
            .find(|watch| watch.id == id && scope.reaches(watch.room))
            .ok_or(WakeError::NoWatch(id))?;
        note.clone_into(&mut watch.note);
        watch.note_at = Some(timestamp_to_api(self.now()));
        self.save_watches(watches).await?;
        Ok(())
    }

    /// Stops watch `id` when `scope` reaches it; the watch, if there was one.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn stop_watch(&self, id: i64, scope: WakeScope) -> Result<Option<Watch>, DbError> {
        let _writing = self.inner.writing.lock().await;
        let mut watches = self.watches().await?;
        let stopped = watches
            .iter()
            .position(|watch| watch.id == id && scope.reaches(watch.room))
            .map(|at| watches.remove(at));
        self.save_watches(watches).await?;
        if let Some(watch) = &stopped {
            let name = watch.title.clone().unwrap_or_else(|| format!("#{id}"));
            self.inner
                .activity
                .note(format!("Stopped watching {name}"))
                .await?;
        }
        Ok(stopped)
    }

    // ---- The tick ----

    /// One look, as the server takes every [`TICK_EVERY`]: the assistant's idle sessions close
    /// ([`crate::services::talk::Assistant::close_idle`]), due routines and check-ins become
    /// events, each room not in a turn wakes for its waiting events (by the wake rule; the rooms
    /// whose news waits longest first, so a wake the hourly ceiling gives back goes to the
    /// oldest news; one room's failure is logged and the others still wake), and each watch due
    /// reminds its room. Nothing but the closing while the server drains for a
    /// shutdown, while the assistant is paused, or while it has nothing to think with
    /// ([`crate::services::talk::Assistant::can_think`]): then everything waits as it is (a
    /// routine still due that day, a check-in or watch past its time, the events) for the
    /// first tick it can think again.
    ///
    /// # Errors
    ///
    /// [`WakeError`].
    pub async fn tick(&self) -> Result<(), WakeError> {
        // Sessions idle too long close whether or not anything wakes (also while paused).
        self.inner.talk.assistant().close_idle();
        // The server is stopping: nothing new starts, and what is due waits for the next start.
        if self.inner.talk.is_draining() {
            return Ok(());
        }
        if !self.is_on().await? {
            return Ok(());
        }
        if !self.inner.talk.assistant().can_think().await {
            tracing::debug!("the assistant has nothing to think with: nothing wakes it");
            return Ok(());
        }
        self.inner.routines.tick(&self.inner.room_service).await?;
        self.checkins_due().await?;
        let mut rooms = self.inner.rooms.list().await?;
        let oldest: HashMap<RoomId, EventId> = self
            .inner
            .events
            .waiting_rooms()
            .await?
            .into_iter()
            .collect();
        // A stable sort: rooms with nothing waiting keep their order, after the others.
        rooms.sort_by_key(|room| oldest.get(&room.id).map_or(i64::MAX, |id| id.get()));
        for room in rooms {
            if room.task.is_some() {
                continue;
            }
            if self.inner.talk.busy(room.id) {
                continue;
            }
            self.inner.talk.drain_waiting(room.id).await;
            if self.inner.talk.busy(room.id) {
                continue;
            }
            if let Err(error) = self.look_at(room.id).await {
                tracing::error!(room = %room.id, %error, "a room could not be woken");
            }
        }
        self.watches_due().await?;
        Ok(())
    }

    /// The owner first (a message of theirs a restart left unanswered, sent again), then the
    /// room's waiting events (by the wake rule).
    async fn look_at(&self, room: RoomId) -> Result<(), WakeError> {
        match self.inner.talk.redeliver(room).await {
            Ok(true) | Err(TalkError::Busy | TalkError::ShuttingDown) => Ok(()),
            Ok(false) => self.wake_room(room).await,
            Err(error) => Err(error.into()),
        }
    }

    /// Keeps ticking every `every` until `stop`; a failed tick is logged and the next one
    /// tries again.
    pub async fn keep_ticking(self, every: Duration, stop: CancellationToken) {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {}
            }
            if let Err(error) = self.tick().await {
                tracing::error!(%error, "the wake tick failed");
            }
        }
    }

    /// Looks at the coding threads once ([`ThreadService::poll`]): each followed thread that
    /// came to an end, or waits for an answer, becomes a `thread` event in Main, which wakes it
    /// at once. How many did.
    ///
    /// # Errors
    ///
    /// [`WakeError::Database`]; the app's failures are kept as the machines' errors.
    pub async fn follow_threads(&self) -> Result<usize, WakeError> {
        let ends = self
            .inner
            .threads
            .poll()
            .await
            .map_err(|error| match error {
                crate::services::threads::ThreadError::Database(error) => {
                    WakeError::Database(error)
                }
                other => WakeError::Threads(other),
            })?;
        for end in &ends {
            self.inner
                .events
                .add(end.event(RoomId::MAIN, &[]), self.now())
                .await?;
        }
        Ok(ends.len())
    }

    /// Follows the coding threads every `every` until `stop` ([`Self::follow_threads`]); a
    /// failed look is logged and the next one tries again.
    pub async fn keep_following(self, every: Duration, stop: CancellationToken) {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {}
            }
            if let Err(error) = self.follow_threads().await {
                tracing::warn!(%error, "could not look at the coding threads");
            }
        }
    }

    /// Check-ins that came due become `checkin` events in the room that asked.
    async fn checkins_due(&self) -> Result<(), DbError> {
        let _writing = self.inner.writing.lock().await;
        let now = timestamp_to_api(self.now());
        let (due, later): (Vec<Checkin>, Vec<Checkin>) = self
            .checkins()
            .await?
            .into_iter()
            .partition(|checkin| checkin.at <= now);
        if due.is_empty() {
            return Ok(());
        }
        for checkin in &due {
            let room = checkin
                .room
                .map_or(RoomId::MAIN, |room| RoomId::new(room.get()));
            let event = NewEvent::new(room, "checkin", format!("Your check-in: {}", checkin.why))
                .once(format!("checkin:{room}:{}", checkin.at));
            self.inner.events.add(event, self.now()).await?;
        }
        self.inner.settings.set(&CHECKINS, &later).await
    }

    /// Wakes `room` for its waiting events when the wake rule says so: one turn with the lines
    /// of the oldest [`PER_WAKE`] events, those marked read; the rest wait for the next wake.
    async fn wake_room(&self, room: RoomId) -> Result<(), WakeError> {
        let waiting = self.inner.events.waiting(room, PER_WAKE).await?;
        let Some(first) = waiting.first() else {
            self.inner
                .offline_since
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&room);
            return Ok(());
        };
        let now = self.now();
        if let Some(targets) = self.inner.targets.get()
            && let ResolvedTarget::Hut {
                hut_label,
                online: false,
                ..
            } = targets.resolve_for(room).await?
        {
            let should_notify = {
                let mut map = self
                    .inner
                    .offline_since
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let (since, alerted) = map.entry(room).or_insert((now, false));
                if !*alerted && now.duration_since(*since) >= UNATTENDED_NOTIFY_AFTER {
                    *alerted = true;
                    true
                } else {
                    false
                }
            };
            if should_notify && room != RoomId::MAIN {
                let room_name = self
                    .inner
                    .rooms
                    .list()
                    .await?
                    .into_iter()
                    .find(|r| r.id == room)
                    .map_or_else(|| format!("room {}", room.get()), |r| r.name);
                if let Some(line) = unattended_waiting_event(&[(room_name, hut_label)]) {
                    self.inner
                        .events
                        .add(NewEvent::new(RoomId::MAIN, "hut", line), now)
                        .await?;
                }
            }
            return Ok(());
        }
        self.inner
            .offline_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&room);
        let kinds: Vec<&str> = waiting.iter().map(|event| event.kind.as_str()).collect();
        if !wakes_now(&kinds, first.at, now) {
            return Ok(());
        }
        let gate = self.gate(room, &waiting, now).await;
        if matches!(gate, WakeGateAction::Hold { .. }) {
            return Ok(());
        }
        let taken = self
            .inner
            .budget
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take(room, now);
        if let Err(ceiling) = taken {
            self.held_back(room, ceiling, waiting.len(), first.at, now);
            return Ok(());
        }
        self.woke(room, now);
        // Taken in one step: an owner's turn starting in the room meanwhile took its own.
        let taken = self.inner.events.take_waiting(room, PER_WAKE).await?;
        if taken.is_empty() {
            return Ok(());
        }
        self.post_wake(room, &taken, gate == WakeGateAction::Ask, now)
            .await
    }

    /// Starts `room`'s turn on the events `taken` (framed as a question when `asked`) and tells
    /// the wake gates which message it started as; a turn that can't start puts them back.
    async fn post_wake(
        &self,
        room: RoomId,
        taken: &[Event],
        asked: bool,
        now: Timestamp,
    ) -> Result<(), WakeError> {
        let text = asked
            .then(|| ASK_LINE.to_owned())
            .into_iter()
            .chain(
                taken
                    .iter()
                    .map(|event| event_line(&event.kind, &event.text)),
            )
            .collect::<Vec<_>>()
            .join("\n");
        match self.inner.talk.post(room, text).await {
            Ok(message) => {
                if let Some(hooks) = self.inner.hooks.get() {
                    hooks.wake_posted(WakePostedEvent {
                        room,
                        message_id: message.id,
                        event_ids: taken.iter().map(|event| event.id.get()).collect(),
                        asked,
                        at: now,
                    });
                }
                Ok(())
            }
            Err(error) => {
                // The turn never started: what it would have read waits for the next wake.
                let read: Vec<EventId> = taken.iter().map(|event| event.id).collect();
                self.inner.events.unhandle(room, &read).await?;
                match error {
                    TalkError::Busy | TalkError::ShuttingDown => {
                        tracing::info!(%room, %error, "a room's wake could not start: its events wait");
                        Ok(())
                    }
                    error => Err(error.into()),
                }
            }
        }
    }

    /// What the wake gates say of `room`'s due batch `waiting`
    /// ([`crate::plugins::HookBus::wake_gate`], which fails open). No gate bound, or events
    /// waiting longer than [`MAX_GATE_HOLD`]: wake.
    async fn gate(&self, room: RoomId, waiting: &[Event], now: Timestamp) -> WakeGateAction {
        let Some(hooks) = self.inner.hooks.get() else {
            return WakeGateAction::Wake;
        };
        if !hooks.has_wake_gate_hooks()
            || waiting
                .first()
                .is_some_and(|first| now.duration_since(first.at) >= MAX_GATE_HOLD)
        {
            return WakeGateAction::Wake;
        }
        let wakes_last_hour = self
            .inner
            .budget
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .room_wakes(room, now);
        let quiet = self
            .inner
            .routines
            .is_quiet()
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "wake gate: quiet hours could not be read");
                false
            });
        let input = WakeGateInput {
            room,
            events: waiting
                .iter()
                .map(|event| WakeGateEvent {
                    id: event.id.get(),
                    kind: event.kind.clone(),
                    text: event.text.clone(),
                    at: event.at,
                })
                .collect(),
            now,
            wakes_last_hour: u32::try_from(wakes_last_hour).unwrap_or(u32::MAX),
            quiet,
        };
        match hooks.wake_gate(&input).await {
            WakeGateAction::Hold { until } if until > now => WakeGateAction::Hold { until },
            WakeGateAction::Hold { .. } => WakeGateAction::Wake,
            action => action,
        }
    }

    /// Notes that `ceiling` holds `room`'s wake back, `waiting` events waiting since `since`:
    /// logged once per stretch, not at every tick.
    fn held_back(
        &self,
        room: RoomId,
        ceiling: Ceiling,
        waiting: usize,
        since: Timestamp,
        now: Timestamp,
    ) {
        let mut held = self
            .inner
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if held.get(&room).is_some_and(|(_, was)| *was == ceiling) {
            return;
        }
        held.insert(room, (now, ceiling));
        tracing::warn!(
            %room,
            ceiling = ceiling.as_str(),
            waiting,
            %since,
            "a room's events wait: the hourly wake ceiling is reached"
        );
    }

    /// Notes that `room` woke: a stretch the ceiling held it back ends, logged with how long.
    fn woke(&self, room: RoomId, now: Timestamp) {
        let ended = self
            .inner
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&room);
        if let Some((since, ceiling)) = ended {
            tracing::info!(
                %room,
                ceiling = ceiling.as_str(),
                held_seconds = now.duration_since(since).as_secs(),
                "a room held back by the hourly wake ceiling woke"
            );
        }
    }

    /// Each watch past its time ends (its room hears so); each one due reminds its room to
    /// look, unless it watches a thread that hasn't changed since its last note.
    async fn watches_due(&self) -> Result<(), WakeError> {
        let _writing = self.inner.writing.lock().await;
        let now_at = self.now();
        let now = timestamp_to_api(now_at);
        let threads = match self.inner.threads.recent().await {
            Ok(threads) => threads,
            Err(error) => {
                tracing::warn!(%error, "watches: the coding threads could not be read");
                Vec::new()
            }
        };
        let mut kept = Vec::new();
        for mut watch in self.watches().await? {
            let room = watch
                .room
                .map_or(RoomId::MAIN, |room| RoomId::new(room.get()));
            if watch.until <= now {
                let seen = if watch.note.is_empty() {
                    "nothing"
                } else {
                    watch.note.as_str()
                };
                let text = format!(
                    "Watch #{} ended (time limit): {}. Last seen: {seen}",
                    watch.id, watch.what
                );
                self.inner
                    .events
                    .add(NewEvent::new(room, "watch", text), now_at)
                    .await?;
                continue;
            }
            if watch.next_at > now {
                kept.push(watch);
                continue;
            }
            let millis = (watch.every * 60_000.0).round();
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a watch's minutes are bounded to a day by the tool"
            )]
            let millis = millis as i64;
            watch.next_at = timestamp_to_api(
                now_at
                    .checked_add(SignedDuration::from_millis(millis))
                    .unwrap_or(now_at),
            );
            let unchanged = watch.thread.as_deref().is_some_and(|thread| {
                threads.iter().any(|known| {
                    known.id == thread
                        && watch
                            .note_at
                            .as_ref()
                            .is_some_and(|noted| known.updated_at <= *noted)
                })
            });
            if !unchanged {
                let last = watch
                    .note_at
                    .as_ref()
                    .map_or_else(|| "never".to_owned(), ToString::to_string);
                let seen = if watch.note.is_empty() {
                    "nothing yet"
                } else {
                    watch.note.as_str()
                };
                let name = watch.title.as_deref().unwrap_or(&watch.what);
                let text = format!(
                    "Watch #{} ({name}): look now. What to watch: {}. Last time ({last}): \
                     {seen}. Update it with watch_note; tell the owner only if something \
                     changed that matters.",
                    watch.id, watch.what
                );
                self.inner
                    .events
                    .add(NewEvent::new(room, "check", text), now_at)
                    .await?;
                watch.check_at = Some(now.clone());
            }
            kept.push(watch);
        }
        self.save_watches(kept).await?;
        Ok(())
    }
}
