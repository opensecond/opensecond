//! Live activities on the iPhones' lock screens: what a task is doing now, kept up to date by
//! push while the app is closed.
//!
//! The service follows the tasks' live events (a plan written or moved along, an ask, an
//! answer, the end) and the rooms' completed turns, and brings each phone's activity in line:
//! it starts one on the phones that gave a start token, updates the ones that show it, and ends
//! them when the work is over. A change of status goes out at once; steps moving along are
//! pushed at most once every [`STEP_EVERY`](opensecond_core::live_activity::STEP_EVERY), always
//! with the state as it is by then ([`pace`]).
//!
//! What a phone shows follows the rooms' notification preferences: a muted room starts none, and
//! a preview that is not full shows no title or step. A phone that took an activity off its
//! screen, or whose token is gone, does not get it again while the work goes on. A family
//! member's rooms never show on the owner's phones.
//!
//! All sending happens in one place, one push after another ([`LiveActivityService::keep_sending`]),
//! so a phone is never sent an older state after a newer one.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jiff::{SignedDuration, Timestamp};
use opensecond_api::live_activity::LiveActivityRegistration;
use opensecond_api::task_live::LiveState;
use opensecond_api::tasks::{Issue, TaskStatus};
use opensecond_core::live_activity::{
    ActivityKey, DONE_STAYS, FORGET_AFTER, LiveActivityAttributes, LiveActivityError,
    LiveActivityEvent, LiveActivityPush, LiveActivityState, LiveActivityStatus, LiveActivityToken,
    MAX_STARTED, Pace, Pushed, pace, short,
};
use opensecond_core::push::{ApnsEnv, plain};
use opensecond_core::room_notifications::{
    HIDDEN_TITLE, NotificationImportance, NotificationPreview,
};
use opensecond_core::task::TaskId;
use opensecond_core::{Clock, DeviceId, RoomId};
use opensecond_db::{
    Database, DbError, FamilyStore, LiveActivityDevice, LiveActivityStore, RoomNotificationStore,
    RoomStore, SettingStore,
};
use opensecond_plugin_sdk::{TurnCompletedEvent, TurnOutcome};
use tokio::sync::Notify;
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;

use super::{ApnsSender, Delivery, PushReport};
use crate::plugins::{KernelEvent, KernelEventBus};
use crate::services::live::LiveHub;
use crate::services::tasks::{TaskError, TaskService};

/// Why a phone's live activity token was not taken.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LiveActivityPushError {
    /// The token or the key is not one (400, with this message).
    #[error(transparent)]
    Refused(#[from] LiveActivityError),
    /// The database failed.
    #[error("database error")]
    Database(#[from] DbError),
}

/// Why an activity could not be brought in line.
#[derive(Debug, thiserror::Error)]
enum SyncError {
    #[error("database error")]
    Database(#[from] DbError),
    #[error("could not read the task")]
    Task(#[from] TaskError),
}

/// What an activity should show.
#[derive(Clone, Debug)]
struct View {
    attributes: LiveActivityAttributes,
    state: LiveActivityState,
    /// The work goes on; none: it is over, and the activity stays this long.
    over: Option<SignedDuration>,
    /// The rooms' preferences let it start on a phone.
    may_start: bool,
}

struct Inner {
    store: LiveActivityStore,
    tasks: TaskService,
    rooms: RoomStore,
    family: FamilyStore,
    settings: SettingStore,
    prefs: RoomNotificationStore,
    live: LiveHub,
    events: KernelEventBus,
    apns: Option<Arc<dyn ApnsSender>>,
    clock: Arc<dyn Clock>,
    /// The last state pushed for each activity, in this process.
    pushed: Mutex<BTreeMap<ActivityKey, Pushed>>,
    /// The activities whose newest state waits its turn, and when that is.
    due: Mutex<BTreeMap<ActivityKey, Timestamp>>,
    /// The activities whose token a phone just gave: it is pushed the state as it is now.
    fresh: Mutex<Vec<(DeviceId, ActivityKey)>>,
    wake: Notify,
}

/// Keeps the iPhones' live activities up to date.
#[derive(Clone)]
pub struct LiveActivityService {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for LiveActivityService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveActivityService")
            .finish_non_exhaustive()
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl LiveActivityService {
    /// A service over `db`'s phones and rooms that shows what `tasks` and the rooms' turns (from
    /// `live` and `events`) are doing, sending through `apns` (none: nothing is sent).
    #[must_use]
    pub fn new(
        db: &Database,
        tasks: TaskService,
        live: LiveHub,
        events: KernelEventBus,
        apns: Option<Arc<dyn ApnsSender>>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                store: db.live_activities(),
                tasks,
                rooms: db.rooms(),
                family: db.family(),
                settings: db.settings(),
                prefs: db.room_notifications(),
                live,
                events,
                apns,
                clock,
                pushed: Mutex::default(),
                due: Mutex::default(),
                fresh: Mutex::default(),
                wake: Notify::new(),
            }),
        }
    }

    /// Keeps one of `device`'s tokens: the one that starts activities on it, or the one of the
    /// activity the registration names, which is then sent what it should show now.
    ///
    /// # Errors
    ///
    /// [`LiveActivityPushError::Refused`] when the token or key is not one,
    /// [`LiveActivityPushError::Database`].
    pub async fn register(
        &self,
        registration: &LiveActivityRegistration,
        device: DeviceId,
    ) -> Result<(), LiveActivityPushError> {
        let now = self.inner.clock.now();
        let token = LiveActivityToken::parse(&registration.token)?;
        let env = ApnsEnv::from_wire(registration.env.as_deref());
        let Some(key) = registration.activity_key.as_deref() else {
            self.inner
                .store
                .register_start(device, &token, env, now)
                .await?;
            tracing::info!(env = env.as_str(), "an iPhone takes live activities");
            return Ok(());
        };
        let key: ActivityKey = key.parse()?;
        if let Ok(before) = now.checked_sub(FORGET_AFTER) {
            self.inner.store.forget_before(before).await?;
        }
        self.inner
            .store
            .register(device, key, &token, env, now)
            .await?;
        locked(&self.inner.fresh).push((device, key));
        self.inner.wake.notify_one();
        Ok(())
    }

    /// Forgets the activity `key` on `device`, which took it off its screen, or everything of
    /// `device` when no key is given: it wants no more activities.
    ///
    /// # Errors
    ///
    /// [`LiveActivityPushError::Refused`] when the key is not one,
    /// [`LiveActivityPushError::Database`].
    pub async fn remove(
        &self,
        key: Option<&str>,
        device: DeviceId,
    ) -> Result<(), LiveActivityPushError> {
        match key {
            Some(key) => {
                let now = self.inner.clock.now();
                self.inner.store.close(device, key.parse()?, now).await?;
            }
            None => self.inner.store.forget_device(device).await?,
        }
        Ok(())
    }

    /// Something about `task` changed: its activity follows, now or when its turn comes
    /// ([`Self::send_due`]). Never fails: what doesn't go out is logged.
    pub async fn task_changed(&self, task: TaskId) -> PushReport {
        self.follow(ActivityKey::Task(task)).await
    }

    /// A turn ended: the activity a phone shows for its room ends with the reply.
    pub async fn turn_completed(&self, turn: &TurnCompletedEvent) -> PushReport {
        let mut report = PushReport::default();
        let key = ActivityKey::Room(turn.room);
        if !self.sending().await {
            return report;
        }
        let done = async {
            let phones = self.inner.store.showing(key).await?;
            if phones.is_empty() {
                return Ok(());
            }
            let Some(view) = self.room_view(turn.room, Some(turn)).await? else {
                return Ok(());
            };
            self.end(&mut report, key, &view, &phones).await
        }
        .await;
        log(key, done);
        report
    }

    /// Sends what waited its turn and is due, and the state of the activities a phone just
    /// registered.
    pub async fn send_due(&self) -> PushReport {
        let mut report = PushReport::default();
        let fresh = std::mem::take(&mut *locked(&self.inner.fresh));
        for (device, key) in fresh {
            add(&mut report, self.refresh(device, key).await);
        }
        let now = self.inner.clock.now();
        let due: Vec<ActivityKey> = {
            let mut waiting = locked(&self.inner.due);
            let due = waiting
                .iter()
                .filter(|(_, at)| **at <= now)
                .map(|(key, _)| *key)
                .collect::<Vec<_>>();
            waiting.retain(|key, _| !due.contains(key));
            due
        };
        for key in due {
            add(&mut report, self.follow(key).await);
        }
        report
    }

    /// Follows the tasks and the turns until `stop`, having first brought every activity left
    /// from before the server started in line.
    pub async fn keep_sending(self, stop: CancellationToken) {
        let mut tasks = self.inner.tasks.live_events().subscribe();
        let mut events = self.inner.events.subscribe();
        self.follow_all().await;
        loop {
            let next = locked(&self.inner.due).values().min().copied();
            let wait = next.map_or(std::time::Duration::from_hours(1), |at| {
                at.duration_since(self.inner.clock.now())
                    .try_into()
                    .unwrap_or_default()
            });
            tokio::select! {
                () = stop.cancelled() => return,
                () = self.inner.wake.notified() => {}
                () = tokio::time::sleep(wait) => {}
                event = tasks.recv() => match event {
                    Ok(event) => {
                        self.task_changed(TaskId::new(event.task_id.get())).await;
                    }
                    Err(RecvError::Lagged(_)) => self.follow_all().await,
                    Err(RecvError::Closed) => return,
                },
                event = events.recv() => match event {
                    Ok(KernelEvent::TurnCompleted(turn)) => {
                        self.turn_completed(&turn).await;
                    }
                    Ok(_) => {}
                    Err(RecvError::Lagged(_)) => self.follow_all().await,
                    Err(RecvError::Closed) => return,
                },
            }
            self.send_due().await;
        }
    }

    /// Brings every activity a phone has a row for in line.
    async fn follow_all(&self) {
        match self.inner.store.keys().await {
            Ok(keys) => {
                for key in keys {
                    self.follow(key).await;
                }
            }
            Err(error) => tracing::error!(%error, "could not read the live activities"),
        }
    }

    /// Whether anything can be sent at all.
    async fn sending(&self) -> bool {
        match &self.inner.apns {
            Some(apns) => apns.ready().await,
            None => false,
        }
    }

    async fn follow(&self, key: ActivityKey) -> PushReport {
        let mut report = PushReport::default();
        if self.sending().await {
            let done = self.bring_in_line(&mut report, key).await;
            log(key, done);
        }
        report
    }

    async fn bring_in_line(
        &self,
        report: &mut PushReport,
        key: ActivityKey,
    ) -> Result<(), SyncError> {
        let store = &self.inner.store;
        if !store.any().await? {
            return Ok(());
        }
        let phones = store.showing(key).await?;
        let Some(view) = self.view(key).await? else {
            return Ok(());
        };
        if view.over.is_some() {
            return self.end(report, key, &view, &phones).await;
        }
        let now = self.inner.clock.now();
        let mut shown = false;
        if view.may_start {
            for phone in store.startable(key, MAX_STARTED).await? {
                let push = LiveActivityPush {
                    event: LiveActivityEvent::Start(view.attributes.clone()),
                    state: view.state.clone(),
                    at: now,
                    urgent: true,
                };
                match self.send(report, &phone, &push).await {
                    Delivery::Delivered => {
                        store
                            .started(phone.device, key, phone.address.env, now)
                            .await?;
                        shown = true;
                    }
                    Delivery::Gone => {
                        store.forget_start(phone.device).await?;
                        report.forgotten += 1;
                    }
                    Delivery::Failed(_) => {}
                }
            }
        }
        if !phones.is_empty() {
            let last = locked(&self.inner.pushed).get(&key).cloned();
            match pace(last.as_ref(), &view.state, now) {
                Pace::Now { urgent } => {
                    let push = LiveActivityPush {
                        event: LiveActivityEvent::Update,
                        state: view.state.clone(),
                        at: now,
                        urgent,
                    };
                    for phone in &phones {
                        self.update(report, key, phone, &push).await?;
                    }
                    shown = true;
                }
                Pace::At(due) => {
                    locked(&self.inner.due).insert(key, due);
                    return Ok(());
                }
                Pace::Same => {}
            }
        }
        locked(&self.inner.due).remove(&key);
        if shown {
            let pushed = Pushed {
                state: view.state,
                at: now,
            };
            locked(&self.inner.pushed).insert(key, pushed);
        }
        Ok(())
    }

    /// Sends `device`, which just gave its token for `key`, what the activity shows now.
    async fn refresh(&self, device: DeviceId, key: ActivityKey) -> PushReport {
        let mut report = PushReport::default();
        if !self.sending().await {
            return report;
        }
        let done = async {
            let phones: Vec<LiveActivityDevice> = self
                .inner
                .store
                .showing(key)
                .await?
                .into_iter()
                .filter(|phone| phone.device == device)
                .collect();
            let Some(view) = self.view(key).await? else {
                return Ok(());
            };
            if view.over.is_some() {
                return self.end(&mut report, key, &view, &phones).await;
            }
            // A turn has nothing to add to what the phone started it with.
            if matches!(key, ActivityKey::Room(_)) {
                return Ok(());
            }
            let push = LiveActivityPush {
                event: LiveActivityEvent::Update,
                state: view.state,
                at: self.inner.clock.now(),
                urgent: false,
            };
            for phone in &phones {
                self.update(&mut report, key, phone, &push).await?;
            }
            Ok(())
        }
        .await;
        log(key, done);
        report
    }

    async fn update(
        &self,
        report: &mut PushReport,
        key: ActivityKey,
        phone: &LiveActivityDevice,
        push: &LiveActivityPush,
    ) -> Result<(), SyncError> {
        if self.send(report, phone, push).await == Delivery::Gone {
            self.inner.store.close(phone.device, key, push.at).await?;
            report.forgotten += 1;
        }
        Ok(())
    }

    /// Ends `key` on `phones` with what `view` says, and forgets it. A phone the end didn't
    /// reach keeps its row: it is tried again when the server next goes over them all.
    async fn end(
        &self,
        report: &mut PushReport,
        key: ActivityKey,
        view: &View,
        phones: &[LiveActivityDevice],
    ) -> Result<(), SyncError> {
        let now = self.inner.clock.now();
        let stays = view.over.unwrap_or_default();
        let push = LiveActivityPush {
            event: LiveActivityEvent::End {
                dismiss_at: now.checked_add(stays).unwrap_or(now),
            },
            state: view.state.clone(),
            at: now,
            urgent: true,
        };
        for phone in phones {
            match self.send(report, phone, &push).await {
                Delivery::Delivered => self.inner.store.forget(phone.device, key).await?,
                Delivery::Gone => {
                    self.inner.store.forget(phone.device, key).await?;
                    report.forgotten += 1;
                }
                Delivery::Failed(_) => {}
            }
        }
        self.inner.store.forget_unreachable(key).await?;
        locked(&self.inner.pushed).remove(&key);
        locked(&self.inner.due).remove(&key);
        Ok(())
    }

    /// Sends one push, counting how it went.
    async fn send(
        &self,
        report: &mut PushReport,
        phone: &LiveActivityDevice,
        push: &LiveActivityPush,
    ) -> Delivery {
        let Some(apns) = &self.inner.apns else {
            return Delivery::Failed("no APNs sender".to_owned());
        };
        let delivery = apns.send_live_activity(&phone.address, push).await;
        match &delivery {
            Delivery::Delivered => report.delivered += 1,
            Delivery::Gone => {}
            Delivery::Failed(reason) => {
                report.failed += 1;
                tracing::warn!(reason, "a live activity push did not go out");
            }
        }
        delivery
    }

    /// What `key` should show now; none when it is not for these phones.
    async fn view(&self, key: ActivityKey) -> Result<Option<View>, SyncError> {
        match key {
            ActivityKey::Task(task) => self.task_view(task).await,
            ActivityKey::Room(room) => self.room_view(room, None).await,
        }
    }

    async fn task_view(&self, task: TaskId) -> Result<Option<View>, SyncError> {
        let Some(issue) = self.inner.tasks.issue(task).await? else {
            return Ok(Some(View::gone(ActivityKey::Task(task))));
        };
        let thread = issue.thread_room.map(|room| RoomId::new(room.get()));
        let room = issue
            .channel_id
            .map_or(RoomId::MAIN, |room| RoomId::new(room.get()));
        for room in [Some(room), thread].into_iter().flatten() {
            if self.inner.family.person_of(room).await?.is_some() {
                return Ok(None);
            }
        }
        let status = status_of(&issue);
        let importance = match status {
            Some(LiveActivityStatus::Waiting | LiveActivityStatus::Blocked) => {
                NotificationImportance::Important
            }
            _ => NotificationImportance::Normal,
        };
        let (allowed, preview) = self.allowed(&[Some(room), thread], importance).await?;
        let channel_title = self.room_name(room).await?;
        let agent_name = match &issue.agent {
            Some(name) => name.clone(),
            None => self.assistant_name().await?,
        };
        let steps = issue
            .plan
            .as_ref()
            .filter(|plan| plan.total > 0)
            .map(|plan| (plan.done, plan.total));
        let urgency =
            effective_ask_urgency(&issue, self.inner.clock.now(), self.inner.tasks.zone());
        let step = status.and_then(|status| {
            step_of(&issue, status).or_else(|| {
                (status == LiveActivityStatus::Waiting).then(|| {
                    opensecond_core::needs_you::format_lock_screen_summary(
                        &agent_name,
                        issue
                            .decision
                            .as_ref()
                            .and_then(|d| d.kind.as_ref())
                            .map(opensecond_api::tasks::AskKind::as_str),
                    )
                })
            })
        });
        let state = LiveActivityState {
            title: short(&issue.title),
            step,
            status: status.unwrap_or(LiveActivityStatus::Done),
            steps,
        };
        let running = issue
            .live
            .as_ref()
            .is_some_and(|live| live.state == LiveState::Running);
        let quiet_waiting = status == Some(LiveActivityStatus::Waiting)
            && urgency == opensecond_core::needs_you::UrgencyTier::Quiet;
        Ok(Some(View {
            may_start: allowed
                && !quiet_waiting
                && (steps.is_some() || running || status != Some(LiveActivityStatus::Working)),
            over: match status {
                Some(LiveActivityStatus::Done) => Some(DONE_STAYS),
                Some(_) => None,
                None => Some(SignedDuration::ZERO),
            },
            state: state.shown(preview, &channel_title),
            attributes: LiveActivityAttributes {
                room,
                thread,
                task: Some(task),
                channel_title,
                agent_name: short(&agent_name),
            }
            .shown(preview),
        }))
    }

    /// A room's turn: over once nothing runs there, with what `turn` came to when it is known.
    async fn room_view(
        &self,
        room: RoomId,
        turn: Option<&TurnCompletedEvent>,
    ) -> Result<Option<View>, SyncError> {
        if self.inner.family.person_of(room).await?.is_some() {
            return Ok(None);
        }
        let (_, preview) = self
            .allowed(&[Some(room)], NotificationImportance::Normal)
            .await?;
        let title = self.room_name(room).await?;
        let outcome = turn.map(|turn| turn.outcome);
        let running = turn.is_none() && self.inner.live.now(room).is_some();
        let state = LiveActivityState {
            title: title.clone(),
            step: turn
                .and_then(|turn| turn.reply_preview.as_deref())
                .map(|reply| short(&plain(reply)))
                .filter(|reply| !reply.is_empty()),
            status: match outcome {
                Some(TurnOutcome::Failed) => LiveActivityStatus::Blocked,
                None if running => LiveActivityStatus::Working,
                _ => LiveActivityStatus::Done,
            },
            steps: None,
        };
        Ok(Some(View {
            may_start: false,
            over: match outcome {
                None if running => None,
                Some(TurnOutcome::NoReply | TurnOutcome::Stopped) => Some(SignedDuration::ZERO),
                _ => Some(DONE_STAYS),
            },
            state: state.shown(preview, &title),
            attributes: LiveActivityAttributes {
                room,
                thread: None,
                task: None,
                channel_title: title,
                agent_name: self.assistant_name().await?,
            }
            .shown(preview),
        }))
    }

    /// Whether every one of `rooms` lets something of this `importance` out, and the preview
    /// that shows the least among them.
    async fn allowed(
        &self,
        rooms: &[Option<RoomId>],
        importance: NotificationImportance,
    ) -> Result<(bool, NotificationPreview), DbError> {
        let now = self.inner.clock.now();
        let mut allowed = true;
        let mut least = NotificationPreview::Full;
        for room in rooms.iter().flatten() {
            let prefs = self.inner.prefs.get_or_default(*room).await?;
            allowed &= prefs.allows(importance, now);
            least = match (least, prefs.preview) {
                (NotificationPreview::Hidden, _) | (_, NotificationPreview::Hidden) => {
                    NotificationPreview::Hidden
                }
                (NotificationPreview::RoomOnly, _) | (_, NotificationPreview::RoomOnly) => {
                    NotificationPreview::RoomOnly
                }
                _ => NotificationPreview::Full,
            };
        }
        Ok((allowed, least))
    }

    async fn room_name(&self, room: RoomId) -> Result<String, DbError> {
        let found = self.inner.rooms.get(room).await?;
        Ok(found.map_or_else(|| HIDDEN_TITLE.to_owned(), |room| short(&room.name)))
    }

    /// The assistant's own name, or the app's when it was given none.
    async fn assistant_name(&self) -> Result<String, DbError> {
        let name = crate::services::ember_name::custom_name(&self.inner.settings).await?;
        Ok(name.map_or_else(|| HIDDEN_TITLE.to_owned(), |name| short(&name)))
    }
}

impl View {
    /// An activity whose task is no more.
    fn gone(key: ActivityKey) -> Self {
        let task = match key {
            ActivityKey::Task(task) => Some(task),
            ActivityKey::Room(_) => None,
        };
        Self {
            attributes: LiveActivityAttributes {
                room: RoomId::MAIN,
                thread: None,
                task,
                channel_title: HIDDEN_TITLE.to_owned(),
                agent_name: HIDDEN_TITLE.to_owned(),
            },
            state: LiveActivityState {
                title: HIDDEN_TITLE.to_owned(),
                step: None,
                status: LiveActivityStatus::Done,
                steps: None,
            },
            over: Some(SignedDuration::ZERO),
            may_start: false,
        }
    }
}

/// What a task's activity says of it; none when nothing goes on (not started, parked, put away):
/// it has no activity.
///
/// A configured agent's task never waits on the person ([`Issue::agent`]): what it asks is
/// for that agent, so it goes on working.
fn status_of(issue: &Issue) -> Option<LiveActivityStatus> {
    if issue.kind.is_some() {
        return None;
    }
    let live = issue.live.as_ref();
    match issue.status {
        TaskStatus::Done => return Some(LiveActivityStatus::Done),
        TaskStatus::Waiting if issue.agent.is_none() => return Some(LiveActivityStatus::Waiting),
        TaskStatus::Working | TaskStatus::Waiting => {}
        // A task not marked yet whose worker is already at it.
        TaskStatus::Todo if live.is_some_and(|live| live.state == LiveState::Running) => {}
        _ => return None,
    }
    if live.is_some_and(|live| {
        matches!(
            live.state,
            LiveState::Parked | LiveState::Held | LiveState::Scheduled
        )
    }) {
        return None;
    }
    let blocked = live.is_some_and(|live| live.blocked)
        || issue
            .plan
            .as_ref()
            .is_some_and(|plan| plan.blocker.is_some());
    Some(if blocked {
        LiveActivityStatus::Blocked
    } else {
        LiveActivityStatus::Working
    })
}

/// The line under the title: what the person is asked, what blocks the work, or the step it is
/// on (what its worker is doing, before it has a plan).
fn step_of(issue: &Issue, status: LiveActivityStatus) -> Option<String> {
    let plan = issue.plan.as_ref();
    let live = issue.live.as_ref();
    let current = || plan.and_then(|plan| plan.current.as_ref().map(|step| step.title.as_str()));
    let says = match status {
        LiveActivityStatus::Waiting => issue
            .action
            .as_deref()
            .or_else(|| issue.decision.as_ref().map(|asked| asked.question.as_str())),
        LiveActivityStatus::Blocked => plan
            .and_then(|plan| plan.blocker.as_deref())
            .or_else(|| live.and_then(|live| live.waiting_on.as_deref()))
            .or_else(current),
        LiveActivityStatus::Working => {
            current().or_else(|| live.and_then(|live| live.doing.as_deref()))
        }
        LiveActivityStatus::Done => None,
    };
    says.map(|text| short(&plain(text)))
        .filter(|text| !text.is_empty())
}

fn add(report: &mut PushReport, more: PushReport) {
    report.delivered += more.delivered;
    report.forgotten += more.forgotten;
    report.failed += more.failed;
}

fn log(key: ActivityKey, done: Result<(), SyncError>) {
    if let Err(error) = done {
        tracing::error!(activity = %key, %error, "a live activity could not be updated");
    }
}

fn effective_ask_urgency(
    issue: &Issue,
    now: Timestamp,
    zone: &jiff::tz::TimeZone,
) -> opensecond_core::needs_you::UrgencyTier {
    let today = now.to_zoned_datetime(zone.clone()).date();
    let waiting_since = issue
        .decision
        .as_ref()
        .and_then(|d| d.asked.as_ref())
        .or(Some(&issue.updated))
        .and_then(|t| t.as_str().parse::<Timestamp>().ok());
    let waiting_age = waiting_since.map(|at| now.duration_since(at));
    let decide_by_days = issue
        .decide_by
        .as_ref()
        .or(issue.deadline.as_ref())
        .and_then(|d| d.as_str().get(..10)?.parse::<jiff::civil::Date>().ok())
        .map(|d| i64::from((d - today).get_days()));
    let hard_deadline = issue.hard_deadline || issue.hard;
    let base_urgency = issue
        .decision
        .as_ref()
        .and_then(|d| d.urgency.as_ref())
        .and_then(|u| opensecond_core::needs_you::UrgencyTier::parse(u.as_str()))
        .unwrap_or_else(|| {
            opensecond_core::needs_you::classify_ask_urgency(
                opensecond_core::needs_you::AskUrgencyInput {
                    kind: issue
                        .decision
                        .as_ref()
                        .and_then(|d| d.kind.as_ref())
                        .map(opensecond_api::tasks::AskKind::as_str),
                    priority: issue.priority,
                    hard_deadline,
                    decide_by_days,
                    blocks_active_work: issue.owner
                        == opensecond_core::task::Owner::Assistant.as_str(),
                    paused: false,
                    waiting_age,
                },
            )
        });
    opensecond_core::needs_you::apply_stale_age_downgrade(
        base_urgency,
        waiting_age,
        hard_deadline,
        decide_by_days,
    )
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn issue(more: Value) -> Issue {
        let mut fields = json!({
            "id": 12, "key": "K-12", "title": "Move the store", "owner": "assistant",
            "status": "working", "goal": null, "project": null, "priority": 0, "due": null,
            "today": false, "decision": null, "action": null,
            "updated": "2026-12-01T10:00:00Z", "done_at": null, "doneAt": null,
        });
        let (Value::Object(all), Value::Object(more)) = (&mut fields, more) else {
            panic!("objects");
        };
        all.extend(more);
        serde_json::from_value(fields).unwrap()
    }

    fn live(state: &str) -> Value {
        json!({ "state": state, "since": null, "alarm": false })
    }

    #[test]
    fn a_task_s_activity_says_where_its_work_is() {
        use LiveActivityStatus::{Blocked, Done, Waiting, Working};
        let blocked = json!({ "done": 1, "total": 3, "blocker": "No access" });
        for (fields, status) in [
            (json!({ "live": live("running") }), Some(Working)),
            (json!({ "live": live("stalled") }), Some(Working)),
            (json!({ "live": live("parked") }), None),
            (json!({ "live": live("scheduled") }), None),
            (json!({ "plan": blocked }), Some(Blocked)),
            (json!({ "status": "waiting" }), Some(Waiting)),
            (
                json!({ "status": "waiting", "agent": "Scout" }),
                Some(Working),
            ),
            (json!({ "status": "done" }), Some(Done)),
            (json!({ "status": "canceled" }), None),
            (json!({ "status": "todo" }), None),
            (
                json!({ "status": "todo", "live": live("running") }),
                Some(Working),
            ),
            (json!({ "kind": "finding" }), None),
        ] {
            assert_eq!(status_of(&issue(fields.clone())), status, "{fields}");
        }
    }

    #[test]
    fn the_line_under_the_title_is_the_step_the_ask_or_the_blocker() {
        let plan = json!({
            "done": 1, "total": 3, "blocker": "No access",
            "current": { "id": 2, "title": "Measure **the** payload", "state": "doing" },
        });
        let task = issue(json!({
            "plan": plan,
            "action": "Approve production deploy",
            "live": live("running"),
        }));
        for (status, line) in [
            (LiveActivityStatus::Working, Some("Measure the payload")),
            (
                LiveActivityStatus::Waiting,
                Some("Approve production deploy"),
            ),
            (LiveActivityStatus::Blocked, Some("No access")),
            (LiveActivityStatus::Done, None),
        ] {
            assert_eq!(step_of(&task, status).as_deref(), line, "{status:?}");
        }
    }
}
