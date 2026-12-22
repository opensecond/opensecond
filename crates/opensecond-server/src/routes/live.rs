//! `GET /api/live?room=`: what the assistant is doing in a room, as server-sent events.

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{FromRequestParts, Query, State};
use axum::http::HeaderName;
use axum::http::request::Parts;
use axum::response::IntoResponse;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::Stream;
use opensecond_api::approvals::{APPROVALS_EVENT, ApprovalsEvent};
use opensecond_api::error::ErrorBody;
use opensecond_api::goals::GOALS_EVENT;
use opensecond_api::live::{
    DELTA_EVENT, LIVE_STREAM_V2, LIVE_STREAM_V3, LIVE_STREAM_V4, Live, LiveDelta, LiveEvent,
    LiveSnapshot, LiveThink, MESSAGE_EVENT, PING_INTERVAL_SECS, PLAN_EVENT, QUEUE_EVENT, RoomQuery,
    RoomStreamEvent, SNAPSHOT_EVENT, STEP_EVENT, SUBAGENT_EVENT, THINK_EVENT, TURN_END_EVENT,
};
use opensecond_api::onboarding::ONBOARDING_CHANGED_EVENT;
use opensecond_api::provisioning::PROVISIONING_EVENT;
use opensecond_api::room_context::{ROOM_CONTEXT_EVENT, RoomContextEvent};
use opensecond_api::room_notifications::{ROOM_NOTIFICATIONS_EVENT, RoomNotificationsEvent};
use opensecond_api::rooms::{ROOMS_EVENT, RoomsEvent};
use opensecond_api::task_live::{TASK_LIVE_EVENT, TaskLiveEvent};
use opensecond_core::RoomId;
use serde::Deserialize;
use tokio::sync::{broadcast, mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::app::AppState;
use crate::convert::room_to_api;
use crate::error::ApiError;
use crate::extract::{RoomParam, Viewer};
use crate::services::live::{LiveHub, Streamed};

/// Asks proxies (nginx) not to buffer the stream.
const NO_BUFFERING: (HeaderName, &str) = (HeaderName::from_static("x-accel-buffering"), "no");

/// Coalescing window for consecutive delta/think chunks on v2 live streams.
const COALESCE_WINDOW: Duration = Duration::from_millis(30);

#[derive(Debug, Default, Deserialize)]
struct VersionParam {
    v: Option<u8>,
}

/// Optional `?v=` query parameter, ignoring malformed values like `RoomParam` does.
#[derive(Clone, Copy, Debug)]
pub(super) struct LiveVersion(Option<u8>);

impl<S: Send + Sync> FromRequestParts<S> for LiveVersion {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let v = Query::<VersionParam>::from_request_parts(parts, state)
            .await
            .ok()
            .and_then(|Query(p)| p.v);
        Ok(Self(v))
    }
}

/// The room's live stream: the room as it is now, then each change, each event's data a
/// `LiveEvent` (a `Live` object while the assistant works, `null` when its turn ends) — or,
/// with `?v=2`, sequenced named events (`snapshot`, `delta`, `think`, `step`, `chat_message`,
/// `turn_end`, and `queue` with the room's queued messages whenever they change); an `approvals` event (`ApprovalsEvent`) when an approval request changes; a
/// `room_notifications` event (`RoomNotificationsEvent`) when room notification preferences
/// change; a `room_context` event (`RoomContextEvent`) when this room's context usage updates or
/// resets; a `rooms` event (`RoomsEvent`) when a room is created, updated, archived, or restored;
/// a `task_live` event (`TaskLiveEvent`) when a task worker starts, updates its activity, or ends;
/// a `goals` event (`GoalsEvent`) when a goal, its links or its nudge snooze change;
/// an `onboarding_changed` event (`OnboardingChangedEvent`) when onboarding progress changes;
/// a `provision` event (`ProvisionProgressEvent`) when a provisioning run changes stage;
/// and a `: ping` comment every 15 s on a quiet stream. Open until the client leaves or
/// the server stops.
#[utoipa::path(
    get,
    path = "/api/live",
    tag = "live",
    security(("bearer" = [])),
    params(RoomQuery),
    responses(
        (
            status = 200,
            description = "A text/event-stream whose every unnamed event's data is a LiveEvent: \
                a Live object while the assistant works, null when its turn has ended; an event \
                named approvals carries an ApprovalsEvent when an approval request changes; an \
                event named room_notifications carries a RoomNotificationsEvent when per-room \
                notification preferences change; an event named room_context carries a \
                RoomContextEvent when this room's conversation context usage updates or resets; \
                an event named rooms carries a RoomsEvent when a room is created, updated, \
                archived, or restored; an event named task_live carries a TaskLiveEvent when a \
                task worker starts, updates its activity step, or ends; an event named \
                plugin_event carries a PluginLiveEvent emitted by a plugin or the kernel; an \
                event named onboarding_changed carries an OnboardingChangedEvent whenever live \
                onboarding readiness or step overrides change; an event named provision carries \
                a ProvisionProgressEvent when a self-hosted server provisioning run advances",
            content_type = "text/event-stream",
            body = LiveEvent
        ),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
 )]
pub(super) async fn live(
    State(app): State<AppState>,
    Viewer(viewer): Viewer,
    RoomParam(asked): RoomParam,
    LiveVersion(v): LiveVersion,
) -> Result<impl IntoResponse, ApiError> {
    let room = app.state().resolve(asked).await?;
    let live_stream: std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> =
        match v {
            Some(version @ (LIVE_STREAM_V2 | LIVE_STREAM_V3 | LIVE_STREAM_V4)) => {
                Box::pin(events_sequenced(
                    app.live().clone(),
                    room,
                    app.stopping().clone(),
                    StreamVersion(version),
                ))
            }
            _ => Box::pin(events(app.live().subscribe(room), app.stopping().clone())),
        };
    let live_and_approvals = futures_util::stream::select(
        live_stream,
        // Approvals are a signed-in device's to hear of, never report mode's pass.
        approval_events(
            viewer.map(|_| app.approvals().events().subscribe()),
            app.stopping().clone(),
        ),
    );
    let live_and_notifs = futures_util::stream::select(
        live_and_approvals,
        room_notification_events(
            app.room_notifications().events().subscribe(),
            app.stopping().clone(),
        ),
    );
    let live_and_context = futures_util::stream::select(
        live_and_notifs,
        room_context_events(
            app.room_context().events().subscribe(),
            room_to_api(room),
            app.stopping().clone(),
        ),
    );
    let live_and_rooms = futures_util::stream::select(
        live_and_context,
        room_list_events(app.rooms().events().subscribe(), app.stopping().clone()),
    );
    let live_rooms_and_tasks = futures_util::stream::select(
        live_and_rooms,
        task_live_events(
            app.tasks().live_events().subscribe(),
            app.stopping().clone(),
        ),
    );
    let live_rooms_tasks_and_goals = futures_util::stream::select(
        live_rooms_and_tasks,
        broadcast_json_events(
            app.plan().events().subscribe(),
            GOALS_EVENT,
            app.stopping().clone(),
        ),
    );
    let live_with_plugins = futures_util::stream::select(
        live_rooms_tasks_and_goals,
        broadcast_json_events(
            app.live().subscribe_plugin_events(),
            opensecond_api::plugins::PLUGIN_EVENT,
            app.stopping().clone(),
        ),
    );
    let live_with_onboarding = futures_util::stream::select(
        live_with_plugins,
        broadcast_json_events(
            app.live().subscribe_onboarding_changed(),
            ONBOARDING_CHANGED_EVENT,
            app.stopping().clone(),
        ),
    );
    let events = futures_util::stream::select(
        live_with_onboarding,
        broadcast_json_events(
            app.live().subscribe_provisioning_progress(),
            PROVISIONING_EVENT,
            app.stopping().clone(),
        ),
    );
    let keep_alive = KeepAlive::new()
        .interval(Duration::from_secs(PING_INTERVAL_SECS))
        .text("ping");
    Ok(([NO_BUFFERING], Sse::new(events).keep_alive(keep_alive)))
}

/// What a sequenced stream's version carries.
#[derive(Clone, Copy, Debug)]
pub(super) struct StreamVersion(pub(super) u8);

impl StreamVersion {
    /// `plan` and `subagent` events (`?v=3` and later).
    const fn v3(self) -> bool {
        self.0 >= LIVE_STREAM_V3
    }

    /// Other Agents' live turns beside the room's own (`?v=4` and later).
    const fn lanes(self) -> bool {
        self.0 >= LIVE_STREAM_V4
    }

    /// `snapshot` as this version sends it: without lanes before `?v=4`.
    fn snapshot(self, mut snap: LiveSnapshot) -> RoomStreamEvent {
        if !self.lanes() {
            snap.lanes.clear();
        }
        RoomStreamEvent::Snapshot(Box::new(snap))
    }
}

enum Coalesced {
    Delta(LiveDelta),
    Think(LiveThink),
}

/// Sequenced v2/v3/v4 room events with ~30 ms coalescing for consecutive `delta`/`think` chunks and
/// automatic snapshot recovery on broadcast lag.
pub(super) fn events_sequenced(
    hub: LiveHub,
    room: RoomId,
    stopping: CancellationToken,
    version: StreamVersion,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let (tx, rx) = mpsc::channel::<Event>(128);
    // Subscribe before the response goes out, never inside the spawned relay: an event published
    // between the reply and the relay's first poll would otherwise be lost to this stream.
    let subscribed = hub.subscribe_v2(room);
    tokio::spawn(relay_sequenced(
        hub, room, stopping, tx, version, subscribed,
    ));
    futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|event| (Ok(event), rx))
    })
}

async fn relay_sequenced(
    hub: LiveHub,
    room: RoomId,
    stopping: CancellationToken,
    tx: mpsc::Sender<Event>,
    version: StreamVersion,
    (initial, mut bcast): (LiveSnapshot, broadcast::Receiver<Streamed>),
) {
    if tx
        .send(stream_event(&version.snapshot(initial)))
        .await
        .is_err()
    {
        return;
    }
    let mut buffered: Option<Coalesced> = None;
    let mut deadline: Option<tokio::time::Instant> = None;
    loop {
        tokio::select! {
            () = tx.closed() => break,
            () = stopping.cancelled() => {
                if let Some(pending) = buffered.take() {
                    drop(tx.send(coalesced_event(pending)).await);
                }
                break;
            }
            () = async {
                if let Some(at) = deadline {
                    tokio::time::sleep_until(at).await;
                }
            }, if deadline.is_some() => {
                deadline = None;
                if let Some(pending) = buffered.take()
                    && tx.send(coalesced_event(pending)).await.is_err()
                {
                    break;
                }
            }
            recv = bcast.recv() => {
                if !handle_sequenced_recv(
                    recv,
                    &hub,
                    room,
                    &tx,
                    &mut buffered,
                    &mut deadline,
                    &mut bcast,
                    version,
                )
                .await
                {
                    break;
                }
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "sequential relay loop state for coalescing and lag snapshot recovery"
)]
async fn handle_sequenced_recv(
    recv: Result<Streamed, broadcast::error::RecvError>,
    hub: &LiveHub,
    room: RoomId,
    tx: &mpsc::Sender<Event>,
    buffered: &mut Option<Coalesced>,
    deadline: &mut Option<tokio::time::Instant>,
    bcast: &mut broadcast::Receiver<Streamed>,
    version: StreamVersion,
) -> bool {
    let recv = match recv {
        // Another Agent's turn: only a stream that keeps a live turn per Agent hears of it.
        Ok(Streamed { lane: true, .. }) if !version.lanes() => return true,
        Ok(Streamed {
            event: RoomStreamEvent::Snapshot(snap),
            ..
        }) => Ok(version.snapshot(*snap)),
        Ok(Streamed { event, .. }) => Ok(event),
        Err(error) => Err(error),
    };
    match recv {
        Ok(RoomStreamEvent::Delta(delta)) => match buffered {
            Some(Coalesced::Delta(prev)) if !delta.start && prev.turn == delta.turn => {
                prev.seq = delta.seq;
                prev.text.push_str(&delta.text);
                true
            }
            _ => {
                if let Some(prev) = buffered.take()
                    && tx.send(coalesced_event(prev)).await.is_err()
                {
                    return false;
                }
                *buffered = Some(Coalesced::Delta(delta));
                *deadline = Some(tokio::time::Instant::now() + COALESCE_WINDOW);
                true
            }
        },
        Ok(RoomStreamEvent::Think(think)) => match buffered {
            Some(Coalesced::Think(prev)) if !think.start && prev.turn == think.turn => {
                prev.seq = think.seq;
                prev.text.push_str(&think.text);
                if think.heading.is_some() {
                    prev.heading = think.heading;
                }
                true
            }
            _ => {
                if let Some(prev) = buffered.take()
                    && tx.send(coalesced_event(prev)).await.is_err()
                {
                    return false;
                }
                *buffered = Some(Coalesced::Think(think));
                *deadline = Some(tokio::time::Instant::now() + COALESCE_WINDOW);
                true
            }
        },
        Ok(RoomStreamEvent::Plan(_) | RoomStreamEvent::Subagent(_)) if !version.v3() => true,
        Ok(other) => {
            *deadline = None;
            if let Some(prev) = buffered.take()
                && tx.send(coalesced_event(prev)).await.is_err()
            {
                return false;
            }
            tx.send(stream_event(&other)).await.is_ok()
        }
        Err(broadcast::error::RecvError::Lagged(_)) => {
            *buffered = None;
            *deadline = None;
            let (snap, fresh) = hub.subscribe_v2(room);
            *bcast = fresh;
            tx.send(stream_event(&version.snapshot(snap))).await.is_ok()
        }
        Err(broadcast::error::RecvError::Closed) => {
            if let Some(prev) = buffered.take() {
                drop(tx.send(coalesced_event(prev)).await);
            }
            false
        }
    }
}

fn coalesced_event(item: Coalesced) -> Event {
    match item {
        Coalesced::Delta(d) => stream_event(&RoomStreamEvent::Delta(d)),
        Coalesced::Think(t) => stream_event(&RoomStreamEvent::Think(t)),
    }
}

fn stream_event(event: &RoomStreamEvent) -> Event {
    let (name, json) = match event {
        RoomStreamEvent::Snapshot(snap) => (SNAPSHOT_EVENT, serde_json::to_string(snap)),
        RoomStreamEvent::Delta(delta) => (DELTA_EVENT, serde_json::to_string(delta)),
        RoomStreamEvent::Think(think) => (THINK_EVENT, serde_json::to_string(think)),
        RoomStreamEvent::Step(step) => (STEP_EVENT, serde_json::to_string(step)),
        RoomStreamEvent::Plan(plan) => (PLAN_EVENT, serde_json::to_string(plan)),
        RoomStreamEvent::Subagent(sub) => (SUBAGENT_EVENT, serde_json::to_string(sub)),
        RoomStreamEvent::Message(msg) => (MESSAGE_EVENT, serde_json::to_string(msg)),
        RoomStreamEvent::TurnEnd(end) => (TURN_END_EVENT, serde_json::to_string(end)),
        RoomStreamEvent::Queue(queue) => (QUEUE_EVENT, serde_json::to_string(queue)),
    };
    let payload = json.unwrap_or_else(|_| "null".to_owned());
    Event::default().event(name).data(payload)
}

/// The receiver's current value, then each change, until the channel closes or `stopping` is
/// cancelled.
pub(crate) fn events(
    receiver: watch::Receiver<Option<Live>>,
    stopping: CancellationToken,
) -> impl Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold(
        (receiver, stopping, true),
        |(mut receiver, stopping, first)| async move {
            if !first {
                tokio::select! {
                    changed = receiver.changed() => changed.ok()?,
                    () = stopping.cancelled() => return None,
                }
            }
            let event = LiveEvent::from(receiver.borrow_and_update().clone());
            Some((Ok(data(&event)), (receiver, stopping, false)))
        },
    )
}

/// Each approvals event sent from now on, as an `approvals` event, until the channel closes or
/// `stopping` is cancelled; none without a receiver.
fn approval_events(
    receiver: Option<watch::Receiver<Option<ApprovalsEvent>>>,
    stopping: CancellationToken,
) -> impl Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold((receiver, stopping), |(receiver, stopping)| async move {
        let mut receiver = receiver?;
        loop {
            tokio::select! {
                changed = receiver.changed() => changed.ok()?,
                () = stopping.cancelled() => return None,
            }
            let Some(event) = receiver.borrow_and_update().clone() else {
                continue;
            };
            // A struct of numbers and words: it always serialises, on one line.
            let json = serde_json::to_string(&event).unwrap_or_else(|_| "null".to_owned());
            let event = Event::default().event(APPROVALS_EVENT).data(json);
            return Some((Ok(event), (Some(receiver), stopping)));
        }
    })
}

/// Each per-room notification configuration update sent from now on, as a `room_notifications`
/// SSE event, until the channel closes or `stopping` is cancelled.
fn room_notification_events(
    receiver: broadcast::Receiver<RoomNotificationsEvent>,
    stopping: CancellationToken,
) -> impl Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold(
        (receiver, stopping),
        |(mut receiver, stopping)| async move {
            loop {
                tokio::select! {
                    recv = receiver.recv() => match recv {
                        Ok(event) => {
                            let json = serde_json::to_string(&event).unwrap_or_else(|_| "null".to_owned());
                            let sse = Event::default().event(ROOM_NOTIFICATIONS_EVENT).data(json);
                            return Some((Ok(sse), (receiver, stopping)));
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => return None,
                    },
                    () = stopping.cancelled() => return None,
                }
            }
        },
    )
}

/// Each context usage update or reset belonging to `api_room`, as a `room_context` SSE event,
/// until the channel closes or `stopping` is cancelled.
fn room_context_events(
    receiver: broadcast::Receiver<RoomContextEvent>,
    api_room: opensecond_api::ids::RoomId,
    stopping: CancellationToken,
) -> impl Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold(
        (receiver, api_room, stopping),
        |(mut receiver, api_room, stopping)| async move {
            loop {
                tokio::select! {
                    recv = receiver.recv() => match recv {
                        Ok(event) if event.room == api_room => {
                            let json = serde_json::to_string(&event).unwrap_or_else(|_| "null".to_owned());
                            let sse = Event::default().event(ROOM_CONTEXT_EVENT).data(json);
                            return Some((Ok(sse), (receiver, api_room, stopping)));
                        }
                        Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => return None,
                    },
                    () = stopping.cancelled() => return None,
                }
            }
        },
    )
}

fn broadcast_json_events<T: serde::Serialize + Clone + Send + 'static>(
    receiver: broadcast::Receiver<T>,
    event_name: &'static str,
    stopping: CancellationToken,
) -> impl Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold(
        (receiver, stopping),
        move |(mut receiver, stopping)| async move {
            loop {
                tokio::select! {
                    recv = receiver.recv() => match recv {
                        Ok(event) => {
                            let json = serde_json::to_string(&event).unwrap_or_else(|_| "null".to_owned());
                            let sse = Event::default().event(event_name).data(json);
                            return Some((Ok(sse), (receiver, stopping)));
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => return None,
                    },
                    () = stopping.cancelled() => return None,
                }
            }
        },
    )
}

/// Each room creation, update, archive, or restore event sent from now on, as a `rooms` SSE
/// event, until the channel closes or `stopping` is cancelled.
fn room_list_events(
    receiver: broadcast::Receiver<RoomsEvent>,
    stopping: CancellationToken,
) -> impl Stream<Item = Result<Event, Infallible>> {
    broadcast_json_events(receiver, ROOMS_EVENT, stopping)
}

/// Each live task state update sent from now on, as a `task_live` SSE event, until the channel
/// closes or `stopping` is cancelled.
fn task_live_events(
    receiver: broadcast::Receiver<TaskLiveEvent>,
    stopping: CancellationToken,
) -> impl Stream<Item = Result<Event, Infallible>> {
    broadcast_json_events(receiver, TASK_LIVE_EVENT, stopping)
}

/// The `data:` line of `event`: its JSON on one line.
fn data(event: &LiveEvent) -> Event {
    // A `LiveEvent` is a struct of strings or null: it always serialises, and compact JSON
    // escapes every newline, which an SSE data line may not hold.
    let json = serde_json::to_string(event).unwrap_or_else(|_| "null".to_owned());
    Event::default().data(json)
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt;

    use super::*;

    /// A change published right after the stream is opened, before its relay task first runs,
    /// still reaches the stream: the subscription is taken when the stream is made.
    #[tokio::test(flavor = "current_thread")]
    async fn an_event_right_after_opening_is_never_lost() {
        let hub = LiveHub::default();
        let room = RoomId::new(1);
        let mut stream = Box::pin(events_sequenced(
            hub.clone(),
            room,
            CancellationToken::new(),
            StreamVersion(LIVE_STREAM_V3),
        ));
        hub.push_queue(room, Vec::new());
        for what in ["the snapshot", "the queue event"] {
            let event = tokio::time::timeout(Duration::from_secs(2), stream.next()).await;
            assert!(event.expect(what).is_some(), "{what}");
        }
    }
}
