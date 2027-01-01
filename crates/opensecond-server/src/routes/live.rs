//! `GET /api/live?room=`: what the assistant is doing in a room, as server-sent events.

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{FromRequestParts, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, StatusCode, Uri};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::Stream;
use opensecond_api::approvals::{APPROVALS_EVENT, ApprovalsEvent};
use opensecond_api::error::ErrorBody;
use opensecond_api::goals::GOALS_EVENT;
use opensecond_api::live::{
    DELTA_EVENT, LIVE_STREAM_V3, LIVE_STREAM_V4, Live, LiveDelta, LiveEvent, LiveFocusReply,
    LiveFocusRequest, LivePlanStatus, LiveSnapshot, LiveStepEvent, LiveStepStatus,
    LiveSubagentStatus, LiveThink, LiveTypingEvent, LiveTypingPlan, LiveTypingState, MESSAGE_EVENT,
    PING_INTERVAL_SECS, PLAN_EVENT, QUEUE_EVENT, RoomQuery, RoomStreamEvent, SNAPSHOT_EVENT,
    STEP_EVENT, SUBAGENT_EVENT, SseCompressMode, THINK_EVENT, TURN_END_EVENT, TYPING_EVENT,
    ThinkingStep, ThinkingStepState,
};
use opensecond_api::onboarding::ONBOARDING_CHANGED_EVENT;
use opensecond_api::provisioning::PROVISIONING_EVENT;
use opensecond_api::room_context::{ROOM_CONTEXT_EVENT, RoomContextEvent};
use opensecond_api::room_notifications::{ROOM_NOTIFICATIONS_EVENT, RoomNotificationsEvent};
use opensecond_api::rooms::{ROOMS_EVENT, RoomsEvent};
use opensecond_api::task_live::{TASK_LIVE_EVENT, TaskLiveEvent};
use opensecond_core::live_delivery::{
    BufferedRelayTracker, DeliveryMode, SeedTurn, ThinkingStepFrame, ThinkingStepPhase,
    TypingFrame, TypingPlanProgress, resolve_live_stream,
};
use opensecond_core::{Clock as _, RoomId};
use serde::Deserialize;
use tokio::sync::{broadcast, mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::app::AppState;
use crate::convert::room_to_api;
use crate::error::ApiError;
use crate::extract::{DeviceSessionOnly, RoomParam, SignedIn, reject_execution_token};
use crate::services::live::{LiveHub, Streamed, is_valid_stream_id, live_plan_to_thinking_steps};
use crate::services::sync::{SyncAccessScope, SyncLiveEvent, SyncServiceError};

/// Asks proxies (nginx) not to buffer the stream.
const NO_BUFFERING: (HeaderName, &str) = (HeaderName::from_static("x-accel-buffering"), "no");

/// Coalescing window for consecutive delta/think chunks on v2 live streams.
const COALESCE_WINDOW: Duration = Duration::from_millis(30);

#[derive(Debug, Default, Deserialize)]
struct StreamQueryParams {
    v: Option<u8>,
    delivery: Option<String>,
    scope: Option<String>,
    since: Option<u64>,
    #[serde(alias = "asAgent")]
    as_agent: Option<String>,
    #[serde(alias = "streamId")]
    stream_id: Option<String>,
    #[serde(alias = "focusRoom")]
    focus_room: Option<i64>,
    #[serde(alias = "sseCompress")]
    sse_compress: Option<String>,
}

/// Optional `?v=`, `?delivery=`, `?scope=`, `?since=`, `?as_agent=`, `?streamId=`, `?focusRoom=`, and `?sseCompress=` query parameters.
#[derive(Clone, Debug)]
pub(super) struct LiveStreamParams {
    v: Option<u8>,
    delivery: Option<DeliveryMode>,
    scope: Option<String>,
    since: Option<u64>,
    as_agent: Option<String>,
    stream_id: Option<String>,
    focus_room: Option<RoomId>,
    sse_compress: Option<SseCompressMode>,
}

impl<S: Send + Sync> FromRequestParts<S> for LiveStreamParams {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let params = Query::<StreamQueryParams>::from_request_parts(parts, state)
            .await
            .ok()
            .map(|Query(p)| p);
        let v = params.as_ref().and_then(|p| p.v);
        let delivery = params
            .as_ref()
            .and_then(|p| p.delivery.as_deref())
            .and_then(DeliveryMode::parse);
        let scope = params
            .as_ref()
            .and_then(|p| p.scope.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let since = params.as_ref().and_then(|p| p.since);
        let as_agent = params
            .as_ref()
            .and_then(|p| p.as_agent.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let stream_id = params
            .as_ref()
            .and_then(|p| p.stream_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let focus_room = params
            .as_ref()
            .and_then(|p| p.focus_room)
            .filter(|id| *id > 0)
            .map(RoomId::new);
        let sse_compress = params
            .as_ref()
            .and_then(|p| p.sse_compress.as_deref())
            .and_then(SseCompressMode::parse);
        Ok(Self {
            v,
            delivery,
            scope,
            since,
            as_agent,
            stream_id,
            focus_room,
            sse_compress,
        })
    }
}

fn resume_cursor(headers: &HeaderMap, since: Option<u64>) -> Option<u64> {
    let last_event_id = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| raw.trim().parse::<u64>().ok());
    match (last_event_id, since) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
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
        (
            status = 403,
            description = "Execution token rejected or requested agent scope denied",
            body = ErrorBody
        ),
    )
 )]
#[expect(
    clippy::too_many_lines,
    reason = "handles execution-token rejection, Home SSE v=5 replay/live merge, and room-scoped SSE streams"
)]
pub(super) async fn live(
    State(app): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    device: Result<SignedIn, ApiError>,
    RoomParam(asked): RoomParam,
    params: LiveStreamParams,
) -> Response {
    if let Err(refused) = reject_execution_token(&headers, &uri, &app) {
        return refused;
    }
    let keep_alive = KeepAlive::new()
        .interval(Duration::from_secs(PING_INTERVAL_SECS))
        .text("ping");
    let resume_since = resume_cursor(&headers, params.since);

    // Global Home SSE v=5 stream: requires a paired device session in BOTH auth modes.
    if params.scope.as_deref() == Some("home") {
        if let Err(err) = SignedIn::acting(device) {
            return err.into_response();
        }
        let access_scope = match app
            .sync()
            .resolve_access_scope(params.as_agent.as_deref(), &[])
            .await
        {
            Ok(scope) => scope,
            Err(SyncServiceError::InvalidAgent(msg) | SyncServiceError::Denied(msg)) => {
                return (StatusCode::FORBIDDEN, axum::Json(ErrorBody::new(msg))).into_response();
            }
            Err(SyncServiceError::Database(err)) => {
                tracing::error!(error = %err, "home live scope resolution failed");
                return ApiError::Internal.into_response();
            }
        };
        // Subscribe BEFORE replaying so no committed event slips between replay and live tail.
        let rx = app.sync().subscribe();
        let replayed = if let Some(since) = resume_since {
            match Box::pin(app.sync().replay_since(since, &access_scope, None)).await {
                Ok(events) => events,
                Err(error) => {
                    tracing::error!(since, %error, "home live SSE replay failed");
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        let initial_focus = params.focus_room.filter(|r| access_scope.allows_room(*r));
        let focus_reg = if let Some(ref stream_id) = params.stream_id {
            if !is_valid_stream_id(stream_id) {
                return (
                    StatusCode::BAD_REQUEST,
                    axum::Json(ErrorBody::new("Invalid streamId.")),
                )
                    .into_response();
            }
            let Some((guard, focus_rx)) =
                app.live().register_focus_stream(stream_id, initial_focus)
            else {
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    axum::Json(ErrorBody::new("Too many active multiplexed live streams.")),
                )
                    .into_response();
            };
            Some((guard, focus_rx))
        } else {
            None
        };
        let resolved = resolve_live_stream(params.v, params.delivery);
        let stream_version =
            StreamVersion(resolved.map_or(opensecond_api::live::LIVE_STREAM_V5, |r| r.version));
        let buffered = resolved.is_some_and(|r| r.buffered);
        let stream = match focus_reg {
            Some((guard, focus_rx)) => {
                let default_agent_name = if buffered {
                    Some(default_agent_name(&app).await)
                } else {
                    None
                };
                // Subscribe before returning HTTP 200 (and before awaiting DB task steps) so
                // events published immediately after connecting are never dropped.
                let initial_room_sub = if let Some(room) = initial_focus {
                    let (snap, sub) = app.live().subscribe_v2(room);
                    let task_steps = app.tasks().thinking_steps_for_room(room).await;
                    Some(InitialRoomSubscription {
                        room,
                        snapshot: snap,
                        receiver: sub,
                        task_steps,
                    })
                } else {
                    None
                };
                let workspace_broadcasts = matches!(access_scope, SyncAccessScope::OwnerWorkspace)
                    .then(|| HomeWorkspaceBroadcasts {
                        approvals: app.approvals().events().subscribe(),
                        goals: app.plan().events().subscribe(),
                        onboarding: app.live().subscribe_onboarding_changed(),
                        provisioning: app.live().subscribe_provisioning_progress(),
                        plugin_events: app.live().subscribe_plugin_events(),
                    });
                futures_util::future::Either::Left(multiplexed_home_stream(MultiplexedHomeConfig {
                    replayed,
                    rx,
                    scope: access_scope,
                    hub: app.live().clone(),
                    tasks: app.tasks().clone(),
                    focus_guard: guard,
                    focus_rx,
                    initial_focus,
                    initial_room_sub,
                    version: stream_version,
                    default_agent_name,
                    workspace_broadcasts,
                    sse_compress: params.sse_compress,
                    stopping: app.stopping().clone(),
                }))
            }
            None => futures_util::future::Either::Right(sync_entity_stream(
                replayed,
                rx,
                access_scope,
                None,
                false,
                params.sse_compress,
                app.stopping().clone(),
            )),
        };
        return ([NO_BUFFERING], Sse::new(stream).keep_alive(keep_alive)).into_response();
    }

    let viewer = match device {
        Ok(SignedIn(id)) => Some(id),
        Err(ApiError::DeviceRequired) => match app.auth_mode() {
            crate::config::AuthMode::Enforce => return ApiError::SignInRequired.into_response(),
            crate::config::AuthMode::Report => {
                app.report_log().note(None, uri.path());
                None
            }
        },
        Err(other) => return other.into_response(),
    };
    if params.as_agent.is_some() && viewer.is_none() {
        return ApiError::SignInRequired.into_response();
    }
    let room = match app.state().resolve(asked).await {
        Ok(room) => room,
        Err(err) => return ApiError::from(err).into_response(),
    };
    let access_scope = if params.as_agent.is_some() {
        match app
            .sync()
            .resolve_access_scope(params.as_agent.as_deref(), &[room])
            .await
        {
            Ok(scope) => scope,
            Err(SyncServiceError::InvalidAgent(msg) | SyncServiceError::Denied(msg)) => {
                return (StatusCode::FORBIDDEN, axum::Json(ErrorBody::new(msg))).into_response();
            }
            Err(SyncServiceError::Database(err)) => {
                tracing::error!(error = %err, "room live scope resolution failed");
                return ApiError::Internal.into_response();
            }
        }
    } else {
        SyncAccessScope::OwnerWorkspace
    };

    let resolved = resolve_live_stream(params.v, params.delivery);
    let is_v5 = resolved.is_some_and(|r| r.version >= opensecond_api::live::LIVE_STREAM_V5);
    let room_sync_stream = if is_v5 {
        let rx = app.sync().subscribe();
        let replayed = if let Some(since) = resume_since {
            match Box::pin(app.sync().replay_since(since, &access_scope, Some(room))).await {
                Ok(events) => events,
                Err(error) => {
                    tracing::error!(%room, since, %error, "room live SSE replay failed");
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        Some(sync_entity_stream(
            replayed,
            rx,
            access_scope.clone(),
            Some(room),
            true,
            params.sse_compress,
            app.stopping().clone(),
        ))
    } else {
        None
    };

    let live_stream =
        build_live_stream(&app, room, resolved, &access_scope, params.sse_compress).await;
    let room_context = room_context_events(
        app.room_context().events().subscribe(),
        room_to_api(room),
        app.stopping().clone(),
    );
    if matches!(access_scope, SyncAccessScope::Scoped { .. }) {
        let scoped_base = futures_util::stream::select(live_stream, room_context);
        let events: std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> =
            if let Some(sync_stream) = room_sync_stream {
                Box::pin(futures_util::stream::select(scoped_base, sync_stream))
            } else {
                Box::pin(scoped_base)
            };
        return ([NO_BUFFERING], Sse::new(events).keep_alive(keep_alive)).into_response();
    }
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
    let live_and_context = futures_util::stream::select(live_and_notifs, room_context);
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
    let base_events = futures_util::stream::select(
        live_with_onboarding,
        broadcast_json_events(
            app.live().subscribe_provisioning_progress(),
            PROVISIONING_EVENT,
            app.stopping().clone(),
        ),
    );
    let events: std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> =
        if let Some(sync_stream) = room_sync_stream {
            Box::pin(futures_util::stream::select(base_events, sync_stream))
        } else {
            Box::pin(base_events)
        };
    ([NO_BUFFERING], Sse::new(events).keep_alive(keep_alive)).into_response()
}

async fn default_agent_name(app: &AppState) -> String {
    app.ember_name()
        .name()
        .await
        .ok()
        .map(|page| page.name)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "OpenSecond".to_owned())
}

async fn build_live_stream(
    app: &AppState,
    room: RoomId,
    resolved: Option<opensecond_core::live_delivery::ResolvedLiveStream>,
    access_scope: &SyncAccessScope,
    sse_compress: Option<SseCompressMode>,
) -> std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> {
    let initial_task_steps = app.tasks().thinking_steps_for_room(room).await;
    match resolved {
        Some(resolved) if resolved.buffered => {
            let default_agent_name = default_agent_name(app).await;
            Box::pin(events_buffered_scoped(
                app.live().clone(),
                room,
                app.stopping().clone(),
                StreamVersion(resolved.version),
                default_agent_name,
                initial_task_steps,
                access_scope.clone(),
                sse_compress,
            ))
        }
        Some(resolved) => Box::pin(events_sequenced_with_steps(
            app.live().clone(),
            room,
            app.stopping().clone(),
            StreamVersion(resolved.version),
            &initial_task_steps,
            sse_compress,
        )),
        None => Box::pin(events(app.live().subscribe(room), app.stopping().clone())),
    }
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
#[cfg(test)]
pub(super) fn events_sequenced(
    hub: LiveHub,
    room: RoomId,
    stopping: CancellationToken,
    version: StreamVersion,
) -> impl Stream<Item = Result<Event, Infallible>> {
    events_sequenced_with_steps(hub, room, stopping, version, &[], None)
}

fn events_sequenced_with_steps(
    hub: LiveHub,
    room: RoomId,
    stopping: CancellationToken,
    version: StreamVersion,
    initial_task_steps: &[ThinkingStep],
    sse_compress: Option<SseCompressMode>,
) -> impl Stream<Item = Result<Event, Infallible>> + use<> {
    let (tx, rx) = mpsc::channel::<Event>(128);
    // Subscribe before the response goes out, never inside the spawned relay: an event published
    // between the reply and the relay's first poll would otherwise be lost to this stream.
    let (mut initial, bcast) = hub.subscribe_v2(room);
    if let Some(live) = initial.live.as_mut() {
        hydrate_thinking_steps(live, initial_task_steps);
    }
    tokio::spawn(relay_sequenced(
        hub,
        room,
        stopping,
        tx,
        version,
        (initial, bcast),
        sse_compress,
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
    sse_compress: Option<SseCompressMode>,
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
                    sse_compress,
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
    sse_compress: Option<SseCompressMode>,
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
            tx.send(stream_event_with_compression(&other, sse_compress))
                .await
                .is_ok()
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
    stream_event_with_compression(event, None)
}

fn stream_event_with_compression(
    event: &RoomStreamEvent,
    sse_compress: Option<SseCompressMode>,
) -> Event {
    if let RoomStreamEvent::Message(msg) = event {
        let payload = serde_json::to_string(msg).unwrap_or_else(|_| "null".to_owned());
        return crate::services::sync::format_chat_message_sse(
            payload,
            msg.seq.filter(|s| *s > 0),
            sse_compress,
        );
    }
    let (name, json) = match event {
        RoomStreamEvent::Snapshot(snap) => (SNAPSHOT_EVENT, serde_json::to_string(snap)),
        RoomStreamEvent::Delta(delta) => (DELTA_EVENT, serde_json::to_string(delta)),
        RoomStreamEvent::Think(think) => (THINK_EVENT, serde_json::to_string(think)),
        RoomStreamEvent::Step(step) => (STEP_EVENT, serde_json::to_string(step)),
        RoomStreamEvent::Plan(plan) => (PLAN_EVENT, serde_json::to_string(plan)),
        RoomStreamEvent::Subagent(sub) => (SUBAGENT_EVENT, serde_json::to_string(sub)),
        RoomStreamEvent::Typing(typing) => (TYPING_EVENT, serde_json::to_string(typing)),
        RoomStreamEvent::Message(_) => {
            return Event::default().event(MESSAGE_EVENT).data("null");
        }
        RoomStreamEvent::TurnEnd(end) => (TURN_END_EVENT, serde_json::to_string(end)),
        RoomStreamEvent::Queue(queue) => (QUEUE_EVENT, serde_json::to_string(queue)),
    };
    let payload = json.unwrap_or_else(|_| "null".to_owned());
    Event::default().event(name).data(payload)
}

#[expect(
    clippy::too_many_arguments,
    reason = "buffered room SSE relay setup including scope filter and optional frame compression"
)]
fn events_buffered_scoped(
    hub: LiveHub,
    room: RoomId,
    stopping: CancellationToken,
    version: StreamVersion,
    default_agent_name: String,
    initial_task_steps: Vec<ThinkingStep>,
    scope: SyncAccessScope,
    sse_compress: Option<SseCompressMode>,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let (tx, rx) = mpsc::channel::<Event>(128);
    let subscribed = hub.subscribe_v2(room);
    tokio::spawn(relay_buffered_scoped(
        hub,
        room,
        stopping,
        tx,
        version,
        default_agent_name,
        initial_task_steps,
        subscribed,
        scope,
        sse_compress,
    ));
    futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|event| (Ok(event), rx))
    })
}

fn api_thinking_steps_to_frames(steps: &[ThinkingStep]) -> Vec<ThinkingStepFrame> {
    steps
        .iter()
        .map(|step| ThinkingStepFrame {
            id: step.id.clone(),
            label: step.label.clone(),
            state: match step.state.as_str() {
                "done" => ThinkingStepPhase::Done,
                "doing" => ThinkingStepPhase::Doing,
                _ => ThinkingStepPhase::Todo,
            },
        })
        .collect()
}

fn hydrate_thinking_steps(live: &mut Live, fallback_task_steps: &[ThinkingStep]) {
    if live.thinking_steps.is_empty() && !live.plan.is_empty() {
        live.thinking_steps = live_plan_to_thinking_steps(&live.plan);
    }
    if live.thinking_steps.is_empty() && !fallback_task_steps.is_empty() {
        live.thinking_steps = fallback_task_steps.to_vec();
    }
}

fn live_message_visible_in_scope(
    scope: &SyncAccessScope,
    room: RoomId,
    msg: &opensecond_api::live::LiveMessageEvent,
) -> bool {
    if matches!(scope, SyncAccessScope::OwnerWorkspace) {
        return true;
    }
    let Ok(ts) = msg.message.at.as_str().parse::<jiff::Timestamp>() else {
        return false;
    };
    scope.allows_message(
        room,
        opensecond_core::MessageId::new(msg.message.id.get()),
        ts,
    )
}

/// Updates the focused room subscribed for ephemeral live events on an active multiplexed
/// Home SSE `v=5` stream opened with `?scope=home&streamId=...`.
#[utoipa::path(
    put,
    path = "/api/live/focus",
    tag = "live",
    security(("bearer" = [])),
    request_body = LiveFocusRequest,
    responses(
        (status = 200, description = "Focused room updated", body = LiveFocusReply),
        (status = 400, description = "Invalid streamId", body = ErrorBody),
        (status = 401, description = "No signed-in device session", body = ErrorBody),
        (status = 404, description = "No active stream matches streamId", body = ErrorBody),
    )
)]
pub(super) async fn focus(
    State(app): State<AppState>,
    _device: DeviceSessionOnly,
    axum::Json(body): axum::Json<LiveFocusRequest>,
) -> Response {
    if !is_valid_stream_id(&body.stream_id) {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(ErrorBody::new("Invalid streamId.")),
        )
            .into_response();
    }
    let room_id = body.room.map(|r| RoomId::new(r.get()));
    if !app.live().set_focus_room(&body.stream_id, room_id) {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(ErrorBody::new("Active live stream not found.")),
        )
            .into_response();
    }
    axum::Json(LiveFocusReply {
        ok: true,
        room: body.room,
        full_ephemeral: true,
    })
    .into_response()
}

struct HomeWorkspaceBroadcasts {
    approvals: watch::Receiver<Option<ApprovalsEvent>>,
    goals: broadcast::Receiver<opensecond_api::goals::GoalsEvent>,
    onboarding: broadcast::Receiver<opensecond_api::onboarding::OnboardingChangedEvent>,
    provisioning: broadcast::Receiver<opensecond_api::provisioning::ProvisionProgressEvent>,
    plugin_events: broadcast::Receiver<opensecond_api::plugins::PluginLiveEvent>,
}

struct BufferedFocusState {
    default_agent_name: String,
    origin: tokio::time::Instant,
    tracker: BufferedRelayTracker,
    pending_steps: std::collections::BTreeMap<u64, LiveStepEvent>,
}

impl BufferedFocusState {
    fn new(default_agent_name: String) -> Self {
        let tracker = BufferedRelayTracker::new("main", default_agent_name.clone());
        Self {
            default_agent_name,
            origin: tokio::time::Instant::now(),
            tracker,
            pending_steps: std::collections::BTreeMap::new(),
        }
    }

    fn reset(&mut self) {
        self.origin = tokio::time::Instant::now();
        self.tracker = BufferedRelayTracker::new("main", self.default_agent_name.clone());
        self.pending_steps.clear();
    }

    fn next_deadline(&self) -> Option<tokio::time::Instant> {
        self.tracker
            .next_deadline_ms()
            .map(|ms| self.origin + Duration::from_millis(ms))
    }

    fn now_ms(&self) -> u64 {
        elapsed_ms(self.origin)
    }
}

struct InitialRoomSubscription {
    room: RoomId,
    snapshot: LiveSnapshot,
    receiver: broadcast::Receiver<Streamed>,
    task_steps: Vec<ThinkingStep>,
}

struct MultiplexedHomeConfig {
    replayed: Vec<SyncLiveEvent>,
    rx: broadcast::Receiver<SyncLiveEvent>,
    scope: SyncAccessScope,
    hub: LiveHub,
    tasks: crate::services::tasks::TaskService,
    focus_guard: crate::services::live::HomeFocusGuard,
    focus_rx: watch::Receiver<Option<RoomId>>,
    initial_focus: Option<RoomId>,
    initial_room_sub: Option<InitialRoomSubscription>,
    version: StreamVersion,
    default_agent_name: Option<String>,
    workspace_broadcasts: Option<HomeWorkspaceBroadcasts>,
    sse_compress: Option<SseCompressMode>,
    stopping: CancellationToken,
}

/// Backpressure policy for a focused-room ephemeral SSE frame on multiplexed Home SSE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EphemeralDelivery {
    /// Reliable delivery (`tx.send().await`): preserved under transient backpressure.
    Reliable,
    /// Non-blocking best-effort delivery (`tx.try_send()`): drops superseded high-frequency
    /// frames when the outbound buffer is full.
    BestEffort,
}

fn focused_room_ephemeral_event(event: &RoomStreamEvent) -> Option<(Event, EphemeralDelivery)> {
    match event {
        RoomStreamEvent::Message(_) => None,
        RoomStreamEvent::Snapshot(_) | RoomStreamEvent::TurnEnd(_) | RoomStreamEvent::Queue(_) => {
            Some((stream_event(event), EphemeralDelivery::Reliable))
        }
        RoomStreamEvent::Delta(_)
        | RoomStreamEvent::Think(_)
        | RoomStreamEvent::Step(_)
        | RoomStreamEvent::Plan(_)
        | RoomStreamEvent::Subagent(_)
        | RoomStreamEvent::Typing(_) => Some((stream_event(event), EphemeralDelivery::BestEffort)),
    }
}

async fn send_focused_event(
    tx: &mpsc::Sender<Event>,
    event: Event,
    delivery: EphemeralDelivery,
) -> bool {
    match delivery {
        EphemeralDelivery::Reliable => tx.send(event).await.is_ok(),
        EphemeralDelivery::BestEffort => match tx.try_send(event) {
            Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => true,
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        },
    }
}

async fn emit_focused_snapshot(
    snap: LiveSnapshot,
    version: StreamVersion,
    buffered: Option<&mut BufferedFocusState>,
    fallback_task_steps: &[ThinkingStep],
    emit_idle_snapshot: bool,
    tx: &mpsc::Sender<Event>,
) -> bool {
    let active = snap.live.is_some() || (version.lanes() && !snap.lanes.is_empty());
    if !emit_idle_snapshot && !active {
        return true;
    }
    if let Some(buf) = buffered {
        buf.pending_steps.clear();
        let fallback_started_at = opensecond_core::SystemClock.now().to_string();
        let now_ms = buf.now_ms();
        let (scrubbed, frames) = scrub_snapshot_and_seed(
            snap,
            version,
            &mut buf.tracker,
            &fallback_started_at,
            fallback_task_steps,
            now_ms,
        );
        if !send_focused_event(
            tx,
            stream_event(&RoomStreamEvent::Snapshot(Box::new(scrubbed))),
            EphemeralDelivery::Reliable,
        )
        .await
        {
            return false;
        }
        for frame in frames {
            if !send_focused_event(
                tx,
                stream_event(&RoomStreamEvent::Typing(typing_frame_to_api(frame))),
                EphemeralDelivery::BestEffort,
            )
            .await
            {
                return false;
            }
        }
        return true;
    }
    let event = version.snapshot(snap);
    if let Some((ev, delivery)) = focused_room_ephemeral_event(&event) {
        return send_focused_event(tx, ev, delivery).await;
    }
    true
}

async fn handle_focused_room_event_streaming(
    streamed: Streamed,
    version: StreamVersion,
    tx: &mpsc::Sender<Event>,
) -> bool {
    if streamed.lane && !version.lanes() {
        return true;
    }
    let event = match streamed.event {
        RoomStreamEvent::Snapshot(snap) => version.snapshot(*snap),
        RoomStreamEvent::Plan(_) | RoomStreamEvent::Subagent(_) if !version.v3() => return true,
        other => other,
    };
    if let Some((ev, delivery)) = focused_room_ephemeral_event(&event) {
        return send_focused_event(tx, ev, delivery).await;
    }
    true
}

#[expect(
    clippy::too_many_lines,
    reason = "handles all RoomStreamEvent variants cleanly for buffered multiplexed Home SSE"
)]
async fn handle_focused_room_event_buffered(
    streamed: Streamed,
    version: StreamVersion,
    buf: &mut BufferedFocusState,
    fallback_task_steps: &[ThinkingStep],
    tx: &mpsc::Sender<Event>,
) -> bool {
    if streamed.lane && !version.lanes() {
        return true;
    }
    let now_ms = buf.now_ms();
    let fallback_started_at = opensecond_core::SystemClock.now().to_string();
    match streamed.event {
        RoomStreamEvent::Snapshot(snap) => {
            emit_focused_snapshot(*snap, version, Some(buf), fallback_task_steps, true, tx).await
        }
        RoomStreamEvent::Delta(delta) => {
            if let Some(frame) = buf.tracker.on_delta(
                delta.turn,
                delta.seq,
                delta.agent_id.as_deref(),
                delta.agent_name.as_deref(),
                &fallback_started_at,
                now_ms,
            ) {
                return send_focused_event(
                    tx,
                    stream_event(&RoomStreamEvent::Typing(typing_frame_to_api(frame))),
                    EphemeralDelivery::BestEffort,
                )
                .await;
            }
            true
        }
        RoomStreamEvent::Think(think) => {
            if let Some(frame) = buf.tracker.on_think(
                think.turn,
                think.seq,
                think.agent_id.as_deref(),
                think.agent_name.as_deref(),
                &fallback_started_at,
                now_ms,
            ) {
                return send_focused_event(
                    tx,
                    stream_event(&RoomStreamEvent::Typing(typing_frame_to_api(frame))),
                    EphemeralDelivery::BestEffort,
                )
                .await;
            }
            true
        }
        RoomStreamEvent::Step(step) => {
            let has_running_tool = step
                .steps
                .iter()
                .any(|s| s.status == LiveStepStatus::Running);
            let typing = buf.tracker.on_step(
                step.turn,
                step.seq,
                step.agent_id.as_deref(),
                step.agent_name.as_deref(),
                step.doing.as_deref(),
                has_running_tool,
                &fallback_started_at,
                now_ms,
            );
            buf.pending_steps.insert(step.turn, step);
            if let Some(frame) = typing {
                return send_focused_event(
                    tx,
                    stream_event(&RoomStreamEvent::Typing(typing_frame_to_api(frame))),
                    EphemeralDelivery::BestEffort,
                )
                .await;
            }
            true
        }
        RoomStreamEvent::Plan(mut plan) => {
            if plan.thinking_steps.is_empty() && !plan.items.is_empty() {
                plan.thinking_steps = live_plan_to_thinking_steps(&plan.items);
            }
            let typing = buf.tracker.on_plan(
                plan.turn,
                plan.seq,
                plan.agent_id.as_deref(),
                plan.agent_name.as_deref(),
                plan_progress(&plan.items),
                api_thinking_steps_to_frames(&plan.thinking_steps),
                &fallback_started_at,
                now_ms,
            );
            if let Some(frame) = typing
                && !send_focused_event(
                    tx,
                    stream_event(&RoomStreamEvent::Typing(typing_frame_to_api(frame))),
                    EphemeralDelivery::BestEffort,
                )
                .await
            {
                return false;
            }
            if version.v3() {
                return send_focused_event(
                    tx,
                    stream_event(&RoomStreamEvent::Plan(plan)),
                    EphemeralDelivery::BestEffort,
                )
                .await;
            }
            true
        }
        RoomStreamEvent::Subagent(sub) => {
            let any_running = sub
                .subagents
                .iter()
                .any(|s| s.status == LiveSubagentStatus::Running);
            let typing = buf.tracker.on_subagent(
                sub.turn,
                sub.seq,
                sub.agent_id.as_deref(),
                sub.agent_name.as_deref(),
                any_running,
                &fallback_started_at,
                now_ms,
            );
            if let Some(frame) = typing
                && !send_focused_event(
                    tx,
                    stream_event(&RoomStreamEvent::Typing(typing_frame_to_api(frame))),
                    EphemeralDelivery::BestEffort,
                )
                .await
            {
                return false;
            }
            if version.v3() {
                return send_focused_event(
                    tx,
                    stream_event(&RoomStreamEvent::Subagent(sub)),
                    EphemeralDelivery::BestEffort,
                )
                .await;
            }
            true
        }
        RoomStreamEvent::Typing(typing) => {
            send_focused_event(
                tx,
                stream_event(&RoomStreamEvent::Typing(typing)),
                EphemeralDelivery::BestEffort,
            )
            .await
        }
        // Persisted chat messages arrive via the Home sync stream; avoid duplicating them here.
        RoomStreamEvent::Message(msg) => {
            if let Some(turn) = msg.turn {
                buf.tracker.clear_pending_step(turn);
                if let Some(step) = buf.pending_steps.remove(&turn) {
                    return send_focused_event(
                        tx,
                        stream_event(&RoomStreamEvent::Step(step)),
                        EphemeralDelivery::BestEffort,
                    )
                    .await;
                }
            }
            true
        }
        RoomStreamEvent::TurnEnd(end) => {
            buf.pending_steps.remove(&end.turn);
            if let Some(idle) = buf.tracker.end_turn(end.turn, end.seq)
                && !send_focused_event(
                    tx,
                    stream_event(&RoomStreamEvent::Typing(typing_frame_to_api(idle))),
                    EphemeralDelivery::BestEffort,
                )
                .await
            {
                return false;
            }
            send_focused_event(
                tx,
                stream_event(&RoomStreamEvent::TurnEnd(end)),
                EphemeralDelivery::Reliable,
            )
            .await
        }
        RoomStreamEvent::Queue(queue) => {
            send_focused_event(
                tx,
                stream_event(&RoomStreamEvent::Queue(queue)),
                EphemeralDelivery::Reliable,
            )
            .await
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "coordinates sync replay/live tail, dynamic room focus switching, buffered timers, and lag recovery"
)]
fn multiplexed_home_stream(
    config: MultiplexedHomeConfig,
) -> std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> {
    let MultiplexedHomeConfig {
        replayed,
        mut rx,
        scope,
        hub,
        tasks,
        focus_guard,
        mut focus_rx,
        initial_focus,
        initial_room_sub,
        version,
        default_agent_name,
        workspace_broadcasts,
        sse_compress,
        stopping,
    } = config;
    let task_stopping = stopping.clone();
    let (tx, out_rx) = mpsc::channel::<Event>(128);
    tokio::spawn(async move {
        let _guard = focus_guard;
        let mut last_seq = 0_u64;
        for ev in replayed {
            if !ev.visible_in(&scope) {
                continue;
            }
            let seq = ev.seq();
            if seq > 0 && seq <= last_seq {
                continue;
            }
            if seq > last_seq {
                last_seq = seq;
            }
            if tx
                .send(ev.to_sse_event_for_scope_with_compression(&scope, sse_compress))
                .await
                .is_err()
            {
                return;
            }
        }
        let mut buffered = default_agent_name.map(BufferedFocusState::new);
        let mut current_focus = initial_focus;
        let (mut room_rx, mut fallback_task_steps) = match initial_room_sub {
            Some(InitialRoomSubscription {
                room,
                snapshot,
                receiver,
                task_steps,
            }) if current_focus == Some(room) && scope.allows_room(room) => {
                if !emit_focused_snapshot(
                    snapshot,
                    version,
                    buffered.as_mut(),
                    &task_steps,
                    false,
                    &tx,
                )
                .await
                {
                    return;
                }
                (Some(receiver), task_steps)
            }
            _ => (None, Vec::new()),
        };
        loop {
            let next_deadline = buffered
                .as_ref()
                .and_then(BufferedFocusState::next_deadline);
            tokio::select! {
                () = tx.closed() => return,
                () = task_stopping.cancelled() => return,
                () = async {
                    if let Some(at) = next_deadline {
                        tokio::time::sleep_until(at).await;
                    }
                }, if next_deadline.is_some() => {
                    if let Some(buf) = buffered.as_mut() {
                        let now_ms = buf.now_ms();
                        for turn in buf.tracker.take_due_steps(now_ms) {
                            if let Some(step) = buf.pending_steps.remove(&turn)
                                && !send_focused_event(
                                    &tx,
                                    stream_event(&RoomStreamEvent::Step(step)),
                                    EphemeralDelivery::BestEffort,
                                )
                                .await
                            {
                                return;
                            }
                        }
                        for frame in buf.tracker.take_due_heartbeats(now_ms) {
                            if !send_focused_event(
                                &tx,
                                stream_event(&RoomStreamEvent::Typing(typing_frame_to_api(frame))),
                                EphemeralDelivery::BestEffort,
                            )
                            .await
                            {
                                return;
                            }
                        }
                    }
                }
                changed = focus_rx.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    let next = *focus_rx.borrow_and_update();
                    if next != current_focus {
                        current_focus = next;
                        if let Some(buf) = buffered.as_mut() {
                            buf.reset();
                        }
                        fallback_task_steps.clear();
                        room_rx = None;
                        if let Some(r) = current_focus.filter(|r| scope.allows_room(*r)) {
                            // Subscribe BEFORE reading task thinking steps so no room event is lost.
                            let (initial_snap, sub) = hub.subscribe_v2(r);
                            fallback_task_steps = tasks.thinking_steps_for_room(r).await;
                            room_rx = Some(sub);
                            if !emit_focused_snapshot(
                                initial_snap,
                                version,
                                buffered.as_mut(),
                                &fallback_task_steps,
                                false,
                                &tx,
                            )
                            .await
                            {
                                return;
                            }
                        }
                    }
                }
                recv = rx.recv() => match recv {
                    Ok(ev) => {
                        if !ev.visible_in(&scope) {
                            continue;
                        }
                        let seq = ev.seq();
                        if seq > 0 && seq <= last_seq {
                            continue;
                        }
                        if seq > last_seq {
                            last_seq = seq;
                        }
                        if tx
                            .send(ev.to_sse_event_for_scope_with_compression(&scope, sse_compress))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                },
                maybe_room = async {
                    match room_rx.as_mut() {
                        Some(sub) => sub.recv().await,
                        None => std::future::pending().await,
                    }
                } => match maybe_room {
                    Ok(streamed) => {
                        let ok = if let Some(buf) = buffered.as_mut() {
                            handle_focused_room_event_buffered(
                                streamed,
                                version,
                                buf,
                                &fallback_task_steps,
                                &tx,
                            )
                            .await
                        } else {
                            handle_focused_room_event_streaming(streamed, version, &tx).await
                        };
                        if !ok {
                            return;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if let Some(focused) = current_focus.filter(|r| scope.allows_room(*r)) {
                            let (snap, fresh) = hub.subscribe_v2(focused);
                            room_rx = Some(fresh);
                            if !emit_focused_snapshot(
                                snap,
                                version,
                                buffered.as_mut(),
                                &fallback_task_steps,
                                true,
                                &tx,
                            )
                            .await
                            {
                                return;
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        room_rx = None;
                    }
                }
            }
        }
    });
    let core = futures_util::stream::unfold(out_rx, |mut rx| async move {
        rx.recv().await.map(|event| (Ok(event), rx))
    });
    let Some(ws) = workspace_broadcasts else {
        return Box::pin(core);
    };
    let with_approvals =
        futures_util::stream::select(core, approval_events(Some(ws.approvals), stopping.clone()));
    let with_goals = futures_util::stream::select(
        with_approvals,
        broadcast_json_events(ws.goals, GOALS_EVENT, stopping.clone()),
    );
    let with_onboarding = futures_util::stream::select(
        with_goals,
        broadcast_json_events(ws.onboarding, ONBOARDING_CHANGED_EVENT, stopping.clone()),
    );
    let with_provisioning = futures_util::stream::select(
        with_onboarding,
        broadcast_json_events(ws.provisioning, PROVISIONING_EVENT, stopping.clone()),
    );
    Box::pin(futures_util::stream::select(
        with_provisioning,
        broadcast_json_events(
            ws.plugin_events,
            opensecond_api::plugins::PLUGIN_EVENT,
            stopping,
        ),
    ))
}

fn sync_entity_stream(
    replayed: Vec<SyncLiveEvent>,
    mut rx: broadcast::Receiver<SyncLiveEvent>,
    scope: SyncAccessScope,
    room_filter: Option<RoomId>,
    skip_live_chat_messages: bool,
    sse_compress: Option<SseCompressMode>,
    stopping: CancellationToken,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let (tx, out_rx) = mpsc::channel::<Event>(128);
    tokio::spawn(async move {
        let mut last_seq = 0_u64;
        for ev in replayed {
            if room_filter.is_some_and(|rf| ev.room_id() != Some(rf)) {
                continue;
            }
            if !ev.visible_in(&scope) {
                continue;
            }
            let seq = ev.seq();
            if seq > 0 && seq <= last_seq {
                continue;
            }
            if seq > last_seq {
                last_seq = seq;
            }
            if tx
                .send(ev.to_sse_event_for_scope_with_compression(&scope, sse_compress))
                .await
                .is_err()
            {
                return;
            }
        }
        loop {
            tokio::select! {
                () = tx.closed() => return,
                () = stopping.cancelled() => return,
                recv = rx.recv() => match recv {
                    Ok(ev) => {
                        if skip_live_chat_messages && ev.is_chat_message() {
                            continue;
                        }
                        if room_filter.is_some_and(|rf| ev.room_id() != Some(rf)) {
                            continue;
                        }
                        if !ev.visible_in(&scope) {
                            continue;
                        }
                        let seq = ev.seq();
                        if seq > 0 && seq <= last_seq {
                            continue;
                        }
                        if seq > last_seq {
                            last_seq = seq;
                        }
                        if tx
                            .send(ev.to_sse_event_for_scope_with_compression(&scope, sse_compress))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        }
    });
    futures_util::stream::unfold(out_rx, |mut rx| async move {
        rx.recv().await.map(|event| (Ok(event), rx))
    })
}

/// Buffered room events (`?delivery=buffered` or `?v=5`): suppresses incremental `delta` and
/// `think` chunks, emits lightweight `event: typing` frames on phase transitions and every 4s,
/// debounces `event: step` updates to 500ms, and emits the complete `chat_message` + `turn_end`.
fn typing_frame_to_api(frame: TypingFrame) -> LiveTypingEvent {
    LiveTypingEvent {
        turn: frame.turn,
        seq: frame.seq,
        agent_id: frame.agent_id,
        agent_name: frame.agent_name,
        state: LiveTypingState::from(frame.state.as_str()),
        hint: frame.hint,
        started_at: opensecond_api::time::Timestamp::from(frame.started_at),
        plan: frame.plan.map(|p| LiveTypingPlan {
            done: p.done,
            total: p.total,
        }),
        thinking_steps: frame
            .thinking_steps
            .into_iter()
            .map(|step| ThinkingStep {
                id: step.id,
                label: step.label,
                state: ThinkingStepState::from(step.state.as_str()),
            })
            .collect(),
    }
}

fn plan_progress(items: &[opensecond_api::live::LivePlanItem]) -> Option<TypingPlanProgress> {
    let mut done = 0_u32;
    let mut total = 0_u32;
    for item in items {
        if item.status == LivePlanStatus::Skipped {
            continue;
        }
        total = total.saturating_add(1);
        if item.status == LivePlanStatus::Done {
            done = done.saturating_add(1);
        }
    }
    (total > 0).then_some(TypingPlanProgress { done, total })
}

fn scrub_live_for_buffered(live: &mut Live) {
    live.text.clear();
    live.doing = opensecond_core::live_delivery::sanitize_typing_hint(live.doing.as_deref());
    live.thinking = None;
    live.thinking_heading = None;
    live.steps.clear();
    live.groups.clear();
}

fn scrub_snapshot_and_seed(
    mut snap: LiveSnapshot,
    version: StreamVersion,
    tracker: &mut BufferedRelayTracker,
    fallback_started_at: &str,
    fallback_task_steps: &[ThinkingStep],
    now_ms: u64,
) -> (LiveSnapshot, Vec<TypingFrame>) {
    if !version.lanes() {
        snap.lanes.clear();
    }
    if let Some(live) = snap.live.as_mut() {
        hydrate_thinking_steps(live, fallback_task_steps);
    }
    for lane in &mut snap.lanes {
        hydrate_thinking_steps(lane, &[]);
    }
    let mut seeds = Vec::new();
    let seq = snap.seq;
    if let Some(live) = snap.live.as_ref()
        && let Some(turn) = live.turn
    {
        let has_running_tool = live
            .steps
            .iter()
            .any(|s| s.status == LiveStepStatus::Running)
            || live
                .subagents
                .iter()
                .any(|s| s.status == LiveSubagentStatus::Running);
        seeds.push(SeedTurn {
            turn,
            seq,
            agent_id: live.agent_id.as_deref(),
            agent_name: live.agent_name.as_deref(),
            started_at: live
                .started_at
                .as_ref()
                .map(opensecond_api::time::Timestamp::as_str),
            doing: live.doing.as_deref(),
            has_text: !live.text.is_empty(),
            has_running_tool,
            plan: plan_progress(&live.plan),
            thinking_steps: api_thinking_steps_to_frames(&live.thinking_steps),
        });
    }
    for lane in &snap.lanes {
        if let Some(turn) = lane.turn {
            let has_running_tool = lane
                .steps
                .iter()
                .any(|s| s.status == LiveStepStatus::Running)
                || lane
                    .subagents
                    .iter()
                    .any(|s| s.status == LiveSubagentStatus::Running);
            seeds.push(SeedTurn {
                turn,
                seq,
                agent_id: lane.agent_id.as_deref(),
                agent_name: lane.agent_name.as_deref(),
                started_at: lane
                    .started_at
                    .as_ref()
                    .map(opensecond_api::time::Timestamp::as_str),
                doing: lane.doing.as_deref(),
                has_text: !lane.text.is_empty(),
                has_running_tool,
                plan: plan_progress(&lane.plan),
                thinking_steps: api_thinking_steps_to_frames(&lane.thinking_steps),
            });
        }
    }
    let frames = tracker.sync_snapshot(&seeds, fallback_started_at, now_ms);
    if let Some(live) = snap.live.as_mut() {
        scrub_live_for_buffered(live);
    }
    for lane in &mut snap.lanes {
        scrub_live_for_buffered(lane);
    }
    (snap, frames)
}

async fn emit_typing(tx: &mpsc::Sender<Event>, frame: TypingFrame) -> bool {
    tx.send(stream_event(&RoomStreamEvent::Typing(typing_frame_to_api(
        frame,
    ))))
    .await
    .is_ok()
}

fn elapsed_ms(origin: tokio::time::Instant) -> u64 {
    u64::try_from(origin.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
#[expect(
    clippy::too_many_arguments,
    reason = "test wrapper forwarding to relay_buffered_scoped with OwnerWorkspace scope"
)]
async fn relay_buffered(
    hub: LiveHub,
    room: RoomId,
    stopping: CancellationToken,
    tx: mpsc::Sender<Event>,
    version: StreamVersion,
    default_agent_name: String,
    initial_task_steps: Vec<ThinkingStep>,
    subscribed: (LiveSnapshot, broadcast::Receiver<Streamed>),
) {
    relay_buffered_scoped(
        hub,
        room,
        stopping,
        tx,
        version,
        default_agent_name,
        initial_task_steps,
        subscribed,
        SyncAccessScope::OwnerWorkspace,
        None,
    )
    .await;
}

#[expect(
    clippy::too_many_arguments,
    reason = "buffered relay loop state with initial task steps, ReadableScope filter, and optional frame compression"
)]
async fn relay_buffered_scoped(
    hub: LiveHub,
    room: RoomId,
    stopping: CancellationToken,
    tx: mpsc::Sender<Event>,
    version: StreamVersion,
    default_agent_name: String,
    initial_task_steps: Vec<ThinkingStep>,
    (initial, mut bcast): (LiveSnapshot, broadcast::Receiver<Streamed>),
    scope: SyncAccessScope,
    sse_compress: Option<SseCompressMode>,
) {
    let origin = tokio::time::Instant::now();
    let mut tracker = BufferedRelayTracker::new("main", default_agent_name);
    let mut pending_steps = std::collections::BTreeMap::<u64, LiveStepEvent>::new();
    let initial_started_at = opensecond_core::SystemClock.now().to_string();
    let (snap, typing_frames) = scrub_snapshot_and_seed(
        initial,
        version,
        &mut tracker,
        &initial_started_at,
        &initial_task_steps,
        0,
    );
    if tx
        .send(stream_event(&RoomStreamEvent::Snapshot(Box::new(snap))))
        .await
        .is_err()
    {
        return;
    }
    for frame in typing_frames {
        if !emit_typing(&tx, frame).await {
            return;
        }
    }
    loop {
        let next_deadline = tracker
            .next_deadline_ms()
            .map(|ms| origin + Duration::from_millis(ms));
        tokio::select! {
            () = tx.closed() => break,
            () = stopping.cancelled() => {
                for (_, step) in std::mem::take(&mut pending_steps) {
                    drop(tx.send(stream_event(&RoomStreamEvent::Step(step))).await);
                }
                break;
            }
            () = async {
                if let Some(at) = next_deadline {
                    tokio::time::sleep_until(at).await;
                }
            }, if next_deadline.is_some() => {
                let now_ms = elapsed_ms(origin);
                for turn in tracker.take_due_steps(now_ms) {
                    if let Some(step) = pending_steps.remove(&turn)
                        && tx.send(stream_event(&RoomStreamEvent::Step(step))).await.is_err()
                    {
                        return;
                    }
                }
                for frame in tracker.take_due_heartbeats(now_ms) {
                    if !emit_typing(&tx, frame).await {
                        return;
                    }
                }
            }
            recv = bcast.recv() => {
                let now_ms = elapsed_ms(origin);
                if !handle_buffered_recv(
                    recv,
                    &hub,
                    room,
                    &tx,
                    &mut tracker,
                    &mut pending_steps,
                    &mut bcast,
                    version,
                    &initial_task_steps,
                    now_ms,
                    &scope,
                    sse_compress,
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
    clippy::too_many_lines,
    reason = "sequential buffered relay loop state for typing transitions, step debounce, and lag recovery"
)]
async fn handle_buffered_recv(
    recv: Result<Streamed, broadcast::error::RecvError>,
    hub: &LiveHub,
    room: RoomId,
    tx: &mpsc::Sender<Event>,
    tracker: &mut BufferedRelayTracker,
    pending_steps: &mut std::collections::BTreeMap<u64, LiveStepEvent>,
    bcast: &mut broadcast::Receiver<Streamed>,
    version: StreamVersion,
    fallback_task_steps: &[ThinkingStep],
    now_ms: u64,
    scope: &SyncAccessScope,
    sse_compress: Option<SseCompressMode>,
) -> bool {
    let fallback_started_at = opensecond_core::SystemClock.now().to_string();
    let event = match recv {
        Ok(Streamed { lane: true, .. }) if !version.lanes() => return true,
        Ok(Streamed { event, .. }) => event,
        Err(broadcast::error::RecvError::Lagged(_)) => {
            pending_steps.clear();
            let (snap, fresh) = hub.subscribe_v2(room);
            *bcast = fresh;
            let (scrubbed, frames) = scrub_snapshot_and_seed(
                snap,
                version,
                tracker,
                &fallback_started_at,
                fallback_task_steps,
                now_ms,
            );
            if tx
                .send(stream_event(&RoomStreamEvent::Snapshot(Box::new(scrubbed))))
                .await
                .is_err()
            {
                return false;
            }
            for frame in frames {
                if !emit_typing(tx, frame).await {
                    return false;
                }
            }
            return true;
        }
        Err(broadcast::error::RecvError::Closed) => {
            for (_, step) in std::mem::take(pending_steps) {
                drop(tx.send(stream_event(&RoomStreamEvent::Step(step))).await);
            }
            return false;
        }
    };
    match event {
        RoomStreamEvent::Snapshot(snap) => {
            pending_steps.clear();
            let (scrubbed, frames) = scrub_snapshot_and_seed(
                *snap,
                version,
                tracker,
                &fallback_started_at,
                fallback_task_steps,
                now_ms,
            );
            if tx
                .send(stream_event(&RoomStreamEvent::Snapshot(Box::new(scrubbed))))
                .await
                .is_err()
            {
                return false;
            }
            for frame in frames {
                if !emit_typing(tx, frame).await {
                    return false;
                }
            }
            true
        }
        RoomStreamEvent::Delta(delta) => {
            if let Some(frame) = tracker.on_delta(
                delta.turn,
                delta.seq,
                delta.agent_id.as_deref(),
                delta.agent_name.as_deref(),
                &fallback_started_at,
                now_ms,
            ) {
                return emit_typing(tx, frame).await;
            }
            true
        }
        RoomStreamEvent::Think(think) => {
            if let Some(frame) = tracker.on_think(
                think.turn,
                think.seq,
                think.agent_id.as_deref(),
                think.agent_name.as_deref(),
                &fallback_started_at,
                now_ms,
            ) {
                return emit_typing(tx, frame).await;
            }
            true
        }
        RoomStreamEvent::Step(step) => {
            let has_running_tool = step
                .steps
                .iter()
                .any(|s| s.status == LiveStepStatus::Running);
            let typing = tracker.on_step(
                step.turn,
                step.seq,
                step.agent_id.as_deref(),
                step.agent_name.as_deref(),
                step.doing.as_deref(),
                has_running_tool,
                &fallback_started_at,
                now_ms,
            );
            pending_steps.insert(step.turn, step);
            if let Some(frame) = typing {
                return emit_typing(tx, frame).await;
            }
            true
        }
        RoomStreamEvent::Plan(mut plan) => {
            if plan.thinking_steps.is_empty() && !plan.items.is_empty() {
                plan.thinking_steps = live_plan_to_thinking_steps(&plan.items);
            }
            let frame = tracker.on_plan(
                plan.turn,
                plan.seq,
                plan.agent_id.as_deref(),
                plan.agent_name.as_deref(),
                plan_progress(&plan.items),
                api_thinking_steps_to_frames(&plan.thinking_steps),
                &fallback_started_at,
                now_ms,
            );
            if let Some(frame) = frame
                && !emit_typing(tx, frame).await
            {
                return false;
            }
            if version.v3() {
                tx.send(stream_event(&RoomStreamEvent::Plan(plan)))
                    .await
                    .is_ok()
            } else {
                true
            }
        }
        RoomStreamEvent::Subagent(sub) => {
            let any_running = sub
                .subagents
                .iter()
                .any(|s| s.status == LiveSubagentStatus::Running);
            let typing = tracker.on_subagent(
                sub.turn,
                sub.seq,
                sub.agent_id.as_deref(),
                sub.agent_name.as_deref(),
                any_running,
                &fallback_started_at,
                now_ms,
            );
            if let Some(frame) = typing
                && !emit_typing(tx, frame).await
            {
                return false;
            }
            if version.v3() {
                tx.send(stream_event(&RoomStreamEvent::Subagent(sub)))
                    .await
                    .is_ok()
            } else {
                true
            }
        }
        RoomStreamEvent::Typing(typing) => tx
            .send(stream_event(&RoomStreamEvent::Typing(typing)))
            .await
            .is_ok(),
        RoomStreamEvent::Message(msg) => {
            if !live_message_visible_in_scope(scope, room, &msg) {
                return true;
            }
            if let Some(turn) = msg.turn {
                tracker.clear_pending_step(turn);
                if let Some(step) = pending_steps.remove(&turn)
                    && tx
                        .send(stream_event(&RoomStreamEvent::Step(step)))
                        .await
                        .is_err()
                {
                    return false;
                }
            }
            tx.send(stream_event_with_compression(
                &RoomStreamEvent::Message(msg),
                sse_compress,
            ))
            .await
            .is_ok()
        }
        RoomStreamEvent::TurnEnd(end) => {
            pending_steps.remove(&end.turn);
            if let Some(idle) = tracker.end_turn(end.turn, end.seq)
                && !emit_typing(tx, idle).await
            {
                return false;
            }
            tx.send(stream_event(&RoomStreamEvent::TurnEnd(end)))
                .await
                .is_ok()
        }
        RoomStreamEvent::Queue(queue) => tx
            .send(stream_event(&RoomStreamEvent::Queue(queue)))
            .await
            .is_ok(),
    }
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

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn buffered_relay_emits_4s_heartbeats_and_debounces_steps_to_500ms() {
        let hub = LiveHub::default();
        let room = RoomId::new(7);
        let (tx, mut rx) = mpsc::channel::<Event>(32);
        let subscribed = hub.subscribe_v2(room);
        let stop = CancellationToken::new();
        let handle = tokio::spawn(relay_buffered(
            hub.clone(),
            room,
            stop.clone(),
            tx,
            StreamVersion(opensecond_api::live::LIVE_STREAM_V5),
            "Lead".to_owned(),
            Vec::new(),
            subscribed,
        ));

        let parse = |ev: Event| format!("{ev:?}");
        // Initial snapshot.
        let snap = parse(rx.recv().await.expect("snapshot"));
        assert!(snap.contains("snapshot"), "{snap}");

        let started = opensecond_api::time::Timestamp::from("2026-12-23T12:00:00Z".to_owned());
        let turn = hub.begin_turn(room, started, Some("Thinking…".to_owned()));
        // Snapshot + immediate typing (thinking).
        assert!(parse(rx.recv().await.expect("turn snapshot")).contains("snapshot"));
        let t1 = parse(rx.recv().await.expect("initial typing"));
        assert!(t1.contains("typing") && t1.contains("thinking"), "{t1}");

        // Two rapid steps within 500ms: first triggers phase transition -> tooling,
        // neither emits a `step` event until 500ms elapses.
        hub.push_doing(room, "Reading a.rs".to_owned());
        let t2 = parse(rx.recv().await.expect("tooling typing"));
        assert!(t2.contains("typing") && t2.contains("tooling"), "{t2}");

        tokio::time::advance(Duration::from_millis(200)).await;
        hub.push_doing(room, "Checking calendar".to_owned());
        tokio::task::yield_now().await;
        assert!(
            rx.try_recv().is_err(),
            "step must stay debounced under 500ms"
        );

        tokio::time::advance(Duration::from_millis(310)).await;
        let debounced_step = parse(rx.recv().await.expect("debounced step"));
        assert!(
            debounced_step.contains("step") && debounced_step.contains("Checking calendar"),
            "{debounced_step}"
        );

        // Text deltas are suppressed; first transitions to composing, second stays silent.
        hub.push_delta(room, true, "Hello ");
        let t3 = parse(rx.recv().await.expect("composing typing"));
        assert!(t3.contains("typing") && t3.contains("composing"), "{t3}");
        hub.push_delta(room, false, "world");
        tokio::task::yield_now().await;
        assert!(rx.try_recv().is_err(), "second delta must stay suppressed");

        // Advance 4s: periodic typing heartbeat fires.
        tokio::time::advance(Duration::from_secs(4)).await;
        let beat = parse(rx.recv().await.expect("4s heartbeat"));
        assert!(
            beat.contains("typing")
                && beat.contains("composing")
                && beat.contains("Checking calendar"),
            "{beat}"
        );

        // Turn end emits typing idle + turn_end.
        hub.end_turn(
            room,
            Some(turn),
            opensecond_api::live::TurnEndReason::Replied,
            None,
        );
        let idle = parse(rx.recv().await.expect("idle typing"));
        assert!(idle.contains("typing") && idle.contains("idle"), "{idle}");
        let end = parse(rx.recv().await.expect("turn_end"));
        assert!(end.contains("turn_end") && end.contains("replied"), "{end}");

        stop.cancel();
        handle.await.expect("relay task exits cleanly");
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "exhaustively verifies every RoomStreamEvent variant in one table"
    )]
    fn focused_room_ephemeral_event_covers_all_variants_and_skips_only_message() {
        use opensecond_api::chat::ChatMessage;
        use opensecond_api::ids::MessageId;
        use opensecond_api::live::{
            LiveMessageEvent, LivePlanEvent, LiveQueueEvent, LiveSubagentEvent, LiveTurnEnd,
            TurnEndReason,
        };
        use opensecond_api::time::Timestamp;

        let ts = Timestamp::from("2026-12-25T12:00:00Z".to_owned());
        let reliable = [
            RoomStreamEvent::Snapshot(Box::new(LiveSnapshot {
                seq: 1,
                live: None,
                lanes: Vec::new(),
            })),
            RoomStreamEvent::TurnEnd(LiveTurnEnd {
                turn: 1,
                seq: 2,
                reason: TurnEndReason::Replied,
                message_id: None,
                agent_id: None,
                agent_name: None,
            }),
            RoomStreamEvent::Queue(LiveQueueEvent { queued: Vec::new() }),
        ];
        for event in &reliable {
            let result = focused_room_ephemeral_event(event);
            assert!(
                matches!(result, Some((_, EphemeralDelivery::Reliable))),
                "expected Reliable delivery"
            );
        }

        let best_effort = [
            RoomStreamEvent::Delta(LiveDelta {
                turn: 1,
                seq: 3,
                start: true,
                text: "hi".to_owned(),
                agent_id: None,
                agent_name: None,
            }),
            RoomStreamEvent::Think(LiveThink {
                turn: 1,
                seq: 4,
                start: true,
                text: "hmm".to_owned(),
                heading: None,
                agent_id: None,
                agent_name: None,
            }),
            RoomStreamEvent::Step(LiveStepEvent {
                turn: 1,
                seq: 5,
                doing: Some("Checking".to_owned()),
                steps: Vec::new(),
                groups: Vec::new(),
                agent_id: None,
                agent_name: None,
            }),
            RoomStreamEvent::Plan(LivePlanEvent {
                turn: 1,
                seq: 6,
                source: None,
                items: Vec::new(),
                thinking_steps: Vec::new(),
                agent_id: None,
                agent_name: None,
            }),
            RoomStreamEvent::Subagent(LiveSubagentEvent {
                turn: 1,
                seq: 7,
                subagents: Vec::new(),
                agent_id: None,
                agent_name: None,
            }),
            RoomStreamEvent::Typing(LiveTypingEvent {
                turn: 1,
                seq: 8,
                agent_id: "main".to_owned(),
                agent_name: "Lead".to_owned(),
                state: LiveTypingState::Thinking,
                hint: None,
                started_at: ts.clone(),
                plan: None,
                thinking_steps: Vec::new(),
            }),
        ];
        for event in &best_effort {
            let result = focused_room_ephemeral_event(event);
            assert!(
                matches!(result, Some((_, EphemeralDelivery::BestEffort))),
                "expected BestEffort delivery"
            );
        }

        let msg = RoomStreamEvent::Message(Box::new(LiveMessageEvent {
            seq: Some(9),
            room_id: Some(opensecond_api::ids::RoomId::new(1)),
            turn: Some(1),
            message: ChatMessage {
                id: MessageId::new(1),
                mine: false,
                event: false,
                text: "hello".to_owned(),
                time: "now".to_owned(),
                at: ts,
                files: Vec::new(),
                reply: None,
                quotes: Vec::new(),
                refs: Vec::new(),
                trace: None,
                threads: Vec::new(),
                rollup: None,
                pinned: false,
                proposals: Vec::new(),
                suggested_replies: Vec::new(),
                author_agent_id: None,
                blocks: Vec::new(),
                recalled_from: Vec::new(),
                queued: false,
            },
            agent_id: None,
            agent_name: None,
            client_id: None,
            is_guest_authored: false,
        }));
        assert!(focused_room_ephemeral_event(&msg).is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn send_focused_event_drops_best_effort_when_full_and_delivers_reliable() {
        let (tx, mut rx) = mpsc::channel::<Event>(1);
        assert!(
            send_focused_event(
                &tx,
                Event::default().event(STEP_EVENT).data("first"),
                EphemeralDelivery::BestEffort,
            )
            .await
        );
        // Channel is now full: best-effort drops without blocking and keeps the loop alive.
        assert!(
            send_focused_event(
                &tx,
                Event::default().event(DELTA_EVENT).data("dropped"),
                EphemeralDelivery::BestEffort,
            )
            .await
        );
        let first = format!("{:?}", rx.recv().await.expect("first event"));
        assert!(first.contains("first"), "{first}");
        // Once drained, reliable delivery succeeds.
        assert!(
            send_focused_event(
                &tx,
                Event::default().event(TURN_END_EVENT).data("done"),
                EphemeralDelivery::Reliable,
            )
            .await
        );
        let done = format!("{:?}", rx.recv().await.expect("reliable event"));
        assert!(done.contains("done"), "{done}");
    }
}
