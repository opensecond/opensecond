//! What the assistant is doing in each room, for the state's `live` and the live stream.
//!
//! Each room has both a [`watch`] channel (for `/api/state` and v1 `/api/live` subscribers) and a
//! sequenced [`broadcast`] channel (for v2 `/api/live?v=2` subscribers receiving incremental
//! deltas, thinking chunks, step updates, committed chat messages, and turn endings).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use opensecond_api::chat::ChatMessage;
use opensecond_api::ids::MessageId as ApiMessageId;
use opensecond_api::live::{
    Live, LiveActivityGroup, LiveDelta, LiveMessageEvent, LivePlanEvent, LivePlanItem,
    LiveQueueEvent, LiveSnapshot, LiveStep, LiveStepEvent, LiveSubagent, LiveSubagentEvent,
    LiveThink, LiveTurnEnd, RoomStreamEvent, ThinkingStep, ThinkingStepState, TurnEndReason,
};
use opensecond_api::onboarding::OnboardingChangedEvent;
use opensecond_api::plugins::PluginLiveEvent;
use opensecond_api::provisioning::ProvisionProgressEvent;
use opensecond_api::time::Timestamp as ApiTimestamp;
use opensecond_core::RoomId;
use tokio::sync::{broadcast, watch};

/// Maximum capacity of the per-room v2 broadcast channel before a slow subscriber lags and receives
/// a fresh snapshot.
const STREAM_CAPACITY: usize = 256;

/// Maximum concurrent multiplexed Home SSE focus registrations retained by [`LiveHub`].
const MAX_FOCUS_STREAMS: usize = 256;

/// Validates a multiplexed Home SSE `streamId` (`1..=64` ASCII letters, digits, `-`, or `_`).
#[must_use]
pub fn is_valid_stream_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// RAII registration guard removing a multiplexed Home SSE stream's focus channel on drop.
#[derive(Debug)]
pub struct HomeFocusGuard {
    stream_id: String,
    registry: Arc<Mutex<HashMap<String, watch::Sender<Option<RoomId>>>>>,
}

impl Drop for HomeFocusGuard {
    fn drop(&mut self) {
        self.registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.stream_id);
    }
}

/// Maximum UTF-8 bytes of live thinking summary retained in [`Live::thinking`].
pub(crate) const MAX_LIVE_THINKING_BYTES: usize = 2048;

/// The Agent a live turn belongs to, as the live stream names it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveAgent {
    /// Its id (`main` for the owner's assistant).
    pub id: String,
    /// Its name, as the apps show it.
    pub name: Option<String>,
}

impl LiveAgent {
    /// The Agent `id`, named `name`.
    #[must_use]
    pub fn new(id: impl Into<String>, name: Option<String>) -> Self {
        Self {
            id: id.into(),
            name,
        }
    }

    fn stamp(&self, live: &mut Live) {
        live.agent_id = Some(self.id.clone());
        live.agent_name.clone_from(&self.name);
    }
}

/// One event of a room's sequenced stream, as the hub broadcasts it.
#[derive(Clone, Debug)]
pub struct Streamed {
    /// The event.
    pub event: RoomStreamEvent,
    /// It belongs to another Agent's turn than the room's own (a lane): only `?v=4` streams
    /// carry it, so an older client keeping one live turn per room never sees it.
    pub lane: bool,
}

#[derive(Debug)]
struct RoomLive {
    watch: watch::Sender<Option<Live>>,
    broadcast: broadcast::Sender<Streamed>,
    seq: u64,
    /// The room's own running (or last) turn id.
    turn: u64,
    /// The last turn id given out in the room, own or lane, so no two turns share one.
    last_turn: u64,
    ended: bool,
    /// The other Agents' running turns, by Agent id.
    lanes: BTreeMap<String, Live>,
    /// The room's own Agent, as its last own turn named it: steps said before a turn begins
    /// (reading new messages) name it too.
    own_agent: Option<LiveAgent>,
}

impl Default for RoomLive {
    fn default() -> Self {
        let (broadcast, _) = broadcast::channel(STREAM_CAPACITY);
        Self {
            watch: watch::Sender::new(None),
            broadcast,
            seq: 0,
            turn: 0,
            last_turn: 0,
            ended: true,
            lanes: BTreeMap::new(),
            own_agent: None,
        }
    }
}

impl RoomLive {
    fn next_turn(&mut self) -> u64 {
        self.last_turn = self.last_turn.max(self.turn) + 1;
        self.last_turn
    }

    fn lanes(&self) -> Vec<Live> {
        self.lanes.values().cloned().collect()
    }

    /// The Agent of the running turn `turn`, the room's own or a lane's.
    fn agent_of(&self, turn: u64) -> (Option<String>, Option<String>) {
        let own = self.watch.borrow();
        let running = own
            .iter()
            .chain(self.lanes.values())
            .find(|live| live.turn == Some(turn));
        attribution(running)
    }

    fn send(&self, event: RoomStreamEvent, lane: bool) {
        drop(self.broadcast.send(Streamed { event, lane }));
    }

    fn snapshot(&self, seq: u64, live: Option<Live>) -> RoomStreamEvent {
        RoomStreamEvent::Snapshot(Box::new(LiveSnapshot {
            seq,
            live,
            lanes: self.lanes(),
        }))
    }

    /// Changes the live value of `lane` (none: the room's own turn) with `change`, which says
    /// whether to tell subscribers (it gets the value before); then broadcasts what `event`
    /// builds from the changed value, its turn id and the next sequence number.
    fn edit(
        &mut self,
        lane: Option<&str>,
        change: impl FnOnce(&mut Live, Option<&Live>) -> bool,
        event: impl FnOnce(&Live, u64, u64) -> RoomStreamEvent,
    ) -> bool {
        let changed = match lane {
            None => {
                let own_turn = self.turn;
                let own_agent = self.own_agent.as_ref();
                let mut changed = None;
                self.watch.send_if_modified(|current| {
                    let mut live = current.clone().unwrap_or_default();
                    if live.turn.is_none() && own_turn > 0 {
                        live.turn = Some(own_turn);
                    }
                    if live.agent_id.is_none()
                        && let Some(agent) = own_agent
                    {
                        agent.stamp(&mut live);
                    }
                    if !change(&mut live, current.as_ref()) {
                        return false;
                    }
                    *current = Some(live.clone());
                    changed = Some(live);
                    true
                });
                if changed.is_some() {
                    self.ended = false;
                }
                changed
            }
            Some(agent) => {
                // A lane's value lives from its start to its end; a late step after its end is
                // dropped rather than starting a turn nobody will end.
                let Some(current) = self.lanes.get_mut(agent) else {
                    return false;
                };
                let mut live = current.clone();
                if !change(&mut live, Some(current)) {
                    return false;
                }
                current.clone_from(&live);
                Some(live)
            }
        };
        if let Some(live) = changed {
            self.seq += 1;
            let turn = live.turn.unwrap_or(self.turn);
            self.send(event(&live, turn, self.seq), lane.is_some());
            true
        } else {
            false
        }
    }
}

/// Every room's live value and global plugin live events.
#[derive(Clone, Debug)]
pub struct LiveHub {
    rooms: Arc<Mutex<HashMap<RoomId, RoomLive>>>,
    focus_streams: Arc<Mutex<HashMap<String, watch::Sender<Option<RoomId>>>>>,
    plugin_events: broadcast::Sender<PluginLiveEvent>,
    onboarding_events: broadcast::Sender<OnboardingChangedEvent>,
    provisioning_events: broadcast::Sender<ProvisionProgressEvent>,
    versioner: Arc<OnceLock<crate::services::state_version::StateVersioner>>,
}

impl Default for LiveHub {
    fn default() -> Self {
        let (plugin_events, _) = broadcast::channel(STREAM_CAPACITY);
        let (onboarding_events, _) = broadcast::channel(STREAM_CAPACITY);
        let (provisioning_events, _) = broadcast::channel(STREAM_CAPACITY);
        Self {
            rooms: Arc::default(),
            focus_streams: Arc::default(),
            plugin_events,
            onboarding_events,
            provisioning_events,
            versioner: Arc::default(),
        }
    }
}

impl LiveHub {
    /// Registers a multiplexed Home SSE `stream_id` with an optional initial focused room.
    /// Returns `None` if `stream_id` is invalid or the registry hit [`MAX_FOCUS_STREAMS`].
    #[must_use]
    pub fn register_focus_stream(
        &self,
        stream_id: &str,
        initial_room: Option<RoomId>,
    ) -> Option<(HomeFocusGuard, watch::Receiver<Option<RoomId>>)> {
        if !is_valid_stream_id(stream_id) {
            return None;
        }
        let (tx, rx) = watch::channel(initial_room);
        let mut map = self
            .focus_streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !map.contains_key(stream_id) && map.len() >= MAX_FOCUS_STREAMS {
            return None;
        }
        map.insert(stream_id.to_owned(), tx);
        Some((
            HomeFocusGuard {
                stream_id: stream_id.to_owned(),
                registry: Arc::clone(&self.focus_streams),
            },
            rx,
        ))
    }

    /// Updates the focused room for an active multiplexed Home SSE `stream_id`.
    /// Returns `false` when no active stream matches `stream_id`.
    #[must_use]
    pub fn set_focus_room(&self, stream_id: &str, room: Option<RoomId>) -> bool {
        if !is_valid_stream_id(stream_id) {
            return false;
        }
        let map = self
            .focus_streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(tx) = map.get(stream_id) else {
            return false;
        };
        tx.send_replace(room);
        true
    }
    /// Attaches the [`StateVersioner`](crate::services::state_version::StateVersioner) that this
    /// hub bumps on every live state mutation.
    pub fn use_versioner(&self, versioner: crate::services::state_version::StateVersioner) {
        drop(self.versioner.set(versioner));
    }

    /// Marks `room`'s room-local state as changed (used for queue mutations without SSE frames).
    pub(crate) fn notify_room_changed(&self, room: RoomId) {
        self.bump_room(room);
    }

    fn bump_room(&self, room: RoomId) {
        if let Some(versioner) = self.versioner.get() {
            versioner.bump_room(room);
        }
    }

    fn bump_room_and_global(&self, room: RoomId) {
        if let Some(versioner) = self.versioner.get() {
            versioner.bump_room_and_global(room);
        }
    }

    fn bump_global(&self) {
        if let Some(versioner) = self.versioner.get() {
            versioner.bump_global();
        }
    }

    /// Agent ids currently running an own turn or a peer lane turn in any room.
    #[must_use]
    pub fn active_agent_ids(&self) -> BTreeSet<String> {
        let mut active = BTreeSet::new();
        let rooms = self.channels();
        for entry in rooms.values() {
            if let Some(own) = entry.watch.borrow().as_ref() {
                if let Some(id) = &own.agent_id {
                    active.insert(id.clone());
                } else {
                    active.insert(opensecond_core::agents::AgentId::MAIN.as_str().to_owned());
                }
            }
            for agent_id in entry.lanes.keys() {
                active.insert(agent_id.clone());
            }
        }
        active
    }

    /// Sets `room`'s live value; subscribers hear of it only if it changed.
    pub fn set(&self, room: RoomId, live: Option<Live>) {
        {
            let mut rooms = self.channels();
            let entry = rooms.entry(room).or_default();
            let mut ending = None;
            let mut changed = false;
            entry.watch.send_if_modified(|current| {
                if *current == live {
                    return false;
                }
                ending = current.take();
                current.clone_from(&live);
                changed = true;
                true
            });
            if !changed {
                return;
            }
            entry.seq += 1;
            let seq = entry.seq;
            if live.is_some() {
                entry.ended = false;
                let event = entry.snapshot(seq, live);
                entry.send(event, false);
            } else if !entry.ended {
                entry.ended = true;
                let (agent_id, agent_name) = attribution(ending.as_ref());
                entry.send(
                    RoomStreamEvent::TurnEnd(LiveTurnEnd {
                        turn: entry.turn,
                        seq,
                        reason: TurnEndReason::Idle,
                        message_id: None,
                        agent_id,
                        agent_name,
                    }),
                    false,
                );
            }
        }
        self.bump_room_and_global(room);
    }

    /// Drops `room`'s live state entry after notifying any connected subscribers that it is idle.
    pub fn forget_room(&self, room: RoomId) {
        let removed = {
            let mut rooms = self.channels();
            if let Some(entry) = rooms.remove(&room) {
                let mut ending = None;
                entry.watch.send_if_modified(|current| {
                    ending = current.take();
                    ending.is_some()
                });
                if !entry.ended {
                    let seq = entry.seq + 1;
                    let (agent_id, agent_name) = attribution(ending.as_ref());
                    entry.send(
                        RoomStreamEvent::TurnEnd(LiveTurnEnd {
                            turn: entry.turn,
                            seq,
                            reason: TurnEndReason::Idle,
                            message_id: None,
                            agent_id,
                            agent_name,
                        }),
                        false,
                    );
                }
                true
            } else {
                false
            }
        };
        if removed {
            self.bump_room_and_global(room);
        }
    }

    /// Changes `room`'s live value with `change` (starting from an empty one when nothing
    /// runs); subscribers hear of it only if it changed.
    pub fn update(&self, room: RoomId, change: impl FnOnce(&mut Live)) {
        let changed = {
            let mut rooms = self.channels();
            let entry = rooms.entry(room).or_default();
            let lanes = entry.lanes();
            entry.edit(
                None,
                |live, current| {
                    change(live);
                    current != Some(live)
                },
                |live, _, seq| {
                    RoomStreamEvent::Snapshot(Box::new(LiveSnapshot {
                        seq,
                        live: Some(live.clone()),
                        lanes,
                    }))
                },
            )
        };
        if changed {
            self.bump_room_and_global(room);
        }
    }

    /// Marks the start of a new turn in `room`, returning its monotonic turn id.
    #[must_use]
    pub fn begin_turn(&self, room: RoomId, started_at: ApiTimestamp, doing: Option<String>) -> u64 {
        self.begin_turn_as(room, started_at, doing, None)
    }

    /// Marks the start of a new turn of the room's own Agent `agent` in `room`, returning its
    /// monotonic turn id; every event of the turn names the Agent.
    #[must_use]
    pub fn begin_turn_as(
        &self,
        room: RoomId,
        started_at: ApiTimestamp,
        doing: Option<String>,
        agent: Option<&LiveAgent>,
    ) -> u64 {
        let turn = {
            let mut rooms = self.channels();
            let entry = rooms.entry(room).or_default();
            let turn = entry.next_turn();
            entry.turn = turn;
            entry.seq += 1;
            entry.ended = false;
            let seq = entry.seq;
            let mut live = Live {
                doing,
                started_at: Some(started_at),
                turn: Some(turn),
                ..Live::default()
            };
            if let Some(agent) = agent {
                agent.stamp(&mut live);
                entry.own_agent = Some(agent.clone());
            }
            entry.watch.send_replace(Some(live.clone()));
            let event = entry.snapshot(seq, Some(live));
            entry.send(event, false);
            turn
        };
        self.bump_room_and_global(room);
        turn
    }

    /// Marks the start of a turn of another Agent than the room's own, on its own lane, beside
    /// the room's own turn; returns its turn id, unique in the room. Its events reach `?v=4`
    /// streams only. A turn the Agent still had running is replaced.
    #[must_use]
    pub fn begin_lane_turn(
        &self,
        room: RoomId,
        agent: &LiveAgent,
        started_at: ApiTimestamp,
        doing: Option<String>,
    ) -> u64 {
        let turn = {
            let mut rooms = self.channels();
            let entry = rooms.entry(room).or_default();
            let turn = entry.next_turn();
            entry.seq += 1;
            let seq = entry.seq;
            let mut live = Live {
                doing,
                started_at: Some(started_at),
                turn: Some(turn),
                ..Live::default()
            };
            agent.stamp(&mut live);
            entry.lanes.insert(agent.id.clone(), live);
            let own = entry.watch.borrow().clone();
            let event = entry.snapshot(seq, own);
            entry.send(event, true);
            turn
        };
        self.bump_room_and_global(room);
        turn
    }

    /// Ends `agent`'s lane turn `turn_id` in `room` (nothing if it is no longer the Agent's
    /// running turn), broadcasting its `turn_end`.
    pub fn end_lane_turn(
        &self,
        room: RoomId,
        agent: &str,
        turn_id: u64,
        reason: TurnEndReason,
        message_id: Option<ApiMessageId>,
    ) {
        {
            let mut rooms = self.channels();
            let Some(entry) = rooms.get_mut(&room) else {
                return;
            };
            if entry.lanes.get(agent).and_then(|live| live.turn) != Some(turn_id) {
                return;
            }
            let ended = entry.lanes.remove(agent);
            entry.seq += 1;
            let seq = entry.seq;
            let (agent_id, agent_name) = attribution(ended.as_ref());
            entry.send(
                RoomStreamEvent::TurnEnd(LiveTurnEnd {
                    turn: turn_id,
                    seq,
                    reason,
                    message_id,
                    agent_id,
                    agent_name,
                }),
                true,
            );
        }
        self.bump_room_and_global(room);
    }

    /// Appends or resets live reply text for `room`'s active turn.
    pub fn push_delta(&self, room: RoomId, start: bool, delta: &str) {
        self.push_delta_in(room, None, start, delta);
    }

    /// Appends or resets live reply text for the turn on `lane` (none: the room's own).
    pub fn push_delta_in(&self, room: RoomId, lane: Option<&str>, start: bool, delta: &str) {
        if !start && delta.is_empty() {
            return;
        }
        self.edit(
            room,
            lane,
            |live, current| {
                if start {
                    live.text.clear();
                }
                live.text.push_str(delta);
                start || current != Some(live)
            },
            |live, turn, seq| {
                let (agent_id, agent_name) = attribution(Some(live));
                RoomStreamEvent::Delta(LiveDelta {
                    turn,
                    seq,
                    start,
                    text: delta.to_owned(),
                    agent_id,
                    agent_name,
                })
            },
        );
    }

    /// Appends or resets live thinking summary text for `room`'s active turn.
    pub fn push_think(&self, room: RoomId, start: bool, delta: &str, heading: Option<String>) {
        self.push_think_in(room, None, start, delta, heading);
    }

    /// Appends or resets live thinking summary text for the turn on `lane` (none: the room's
    /// own).
    pub fn push_think_in(
        &self,
        room: RoomId,
        lane: Option<&str>,
        start: bool,
        delta: &str,
        heading: Option<String>,
    ) {
        if !start && delta.is_empty() && heading.is_none() {
            return;
        }
        let sent_heading = heading.clone();
        self.edit(
            room,
            lane,
            |live, current| {
                let buf = live.thinking.get_or_insert_with(String::new);
                if start {
                    buf.clear();
                    live.thinking_heading = None;
                }
                buf.push_str(delta);
                if buf.len() > MAX_LIVE_THINKING_BYTES {
                    let mut cut = buf.len() - MAX_LIVE_THINKING_BYTES;
                    while cut < buf.len() && !buf.is_char_boundary(cut) {
                        cut += 1;
                    }
                    buf.drain(..cut);
                }
                if let Some(h) = heading {
                    live.thinking_heading = Some(h);
                }
                start || current != Some(live)
            },
            |live, turn, seq| {
                let (agent_id, agent_name) = attribution(Some(live));
                RoomStreamEvent::Think(LiveThink {
                    turn,
                    seq,
                    start,
                    text: delta.to_owned(),
                    heading: sent_heading,
                    agent_id,
                    agent_name,
                })
            },
        );
    }

    /// Updates `room`'s `doing` status line without altering existing steps or groups.
    pub fn push_doing(&self, room: RoomId, doing: String) {
        self.push_doing_in(room, None, doing);
    }

    /// Updates the `doing` status line of the turn on `lane` (none: the room's own).
    pub fn push_doing_in(&self, room: RoomId, lane: Option<&str>, doing: String) {
        let changed = self.edit(
            room,
            lane,
            |live, _| {
                if live.doing.as_deref() == Some(doing.as_str()) {
                    return false;
                }
                live.doing = Some(doing);
                true
            },
            step_event,
        );
        if changed {
            self.bump_room_and_global(room);
        }
    }

    /// Updates `room`'s step trail, grouped summaries, and `doing` status line as one change.
    pub fn push_activity(
        &self,
        room: RoomId,
        doing: Option<String>,
        steps: &[LiveStep],
        groups: &[LiveActivityGroup],
    ) {
        self.push_activity_in(room, None, doing, steps, groups);
    }

    /// Updates the step trail, grouped summaries, and `doing` line of the turn on `lane` (none:
    /// the room's own) as one change.
    pub fn push_activity_in(
        &self,
        room: RoomId,
        lane: Option<&str>,
        doing: Option<String>,
        steps: &[LiveStep],
        groups: &[LiveActivityGroup],
    ) {
        let mut doing_changed = false;
        let changed = self.edit(
            room,
            lane,
            |live, current| {
                if let Some(doing) = doing {
                    if live.doing.as_deref() != Some(doing.as_str()) {
                        doing_changed = true;
                    }
                    live.doing = Some(doing);
                }
                if live.steps != steps {
                    live.steps = steps.to_vec();
                }
                if live.groups != groups {
                    live.groups = groups.to_vec();
                }
                current != Some(live)
            },
            step_event,
        );
        if changed && doing_changed {
            self.bump_global();
        }
    }

    /// Replaces `room`'s live turn checklist and emits an `event: plan` frame for v3 streams.
    pub fn push_plan(&self, room: RoomId, source: Option<String>, items: &[LivePlanItem]) {
        self.push_plan_in(room, None, source, items);
    }

    /// Replaces `room`'s live turn checklist ONLY while the room's own turn is currently running,
    /// so updating a persisted task/thread plan never flips an idle room into working.
    pub fn push_plan_if_working(
        &self,
        room: RoomId,
        source: Option<String>,
        items: &[LivePlanItem],
    ) {
        let thinking_steps = live_plan_to_thinking_steps(items);
        let changed = {
            let mut rooms = self.channels();
            let Some(entry) = rooms.get_mut(&room) else {
                return;
            };
            if entry.watch.borrow().is_none() {
                return;
            }
            entry.edit(
                None,
                |live, _| {
                    if live.plan == items && live.thinking_steps == thinking_steps {
                        return false;
                    }
                    live.plan = items.to_vec();
                    live.thinking_steps.clone_from(&thinking_steps);
                    true
                },
                |live, turn, seq| {
                    let (agent_id, agent_name) = attribution(Some(live));
                    RoomStreamEvent::Plan(LivePlanEvent {
                        turn,
                        seq,
                        source,
                        items: live.plan.clone(),
                        thinking_steps: live.thinking_steps.clone(),
                        agent_id,
                        agent_name,
                    })
                },
            )
        };
        if changed {
            self.bump_room(room);
        }
    }

    /// Replaces the live checklist of the turn on `lane` (none: the room's own).
    pub fn push_plan_in(
        &self,
        room: RoomId,
        lane: Option<&str>,
        source: Option<String>,
        items: &[LivePlanItem],
    ) {
        let thinking_steps = live_plan_to_thinking_steps(items);
        self.edit(
            room,
            lane,
            |live, _| {
                if live.plan == items && live.thinking_steps == thinking_steps {
                    return false;
                }
                live.plan = items.to_vec();
                live.thinking_steps.clone_from(&thinking_steps);
                true
            },
            |live, turn, seq| {
                let (agent_id, agent_name) = attribution(Some(live));
                RoomStreamEvent::Plan(LivePlanEvent {
                    turn,
                    seq,
                    source,
                    items: live.plan.clone(),
                    thinking_steps: live.thinking_steps.clone(),
                    agent_id,
                    agent_name,
                })
            },
        );
    }

    /// Replaces `room`'s helper subagents telemetry and emits `event: subagent` for v3 streams.
    pub fn push_subagents(&self, room: RoomId, subagents: &[LiveSubagent]) {
        self.push_subagents_in(room, None, subagents);
    }

    /// Replaces the helper subagents of the turn on `lane` (none: the room's own).
    pub fn push_subagents_in(&self, room: RoomId, lane: Option<&str>, subagents: &[LiveSubagent]) {
        self.edit(
            room,
            lane,
            |live, _| {
                if live.subagents == subagents {
                    return false;
                }
                live.subagents = subagents.to_vec();
                true
            },
            |live, turn, seq| {
                let (agent_id, agent_name) = attribution(Some(live));
                RoomStreamEvent::Subagent(LiveSubagentEvent {
                    turn,
                    seq,
                    subagents: live.subagents.clone(),
                    agent_id,
                    agent_name,
                })
            },
        );
    }

    /// Pushes a committed chat message immediately to v2 room stream subscribers; when `turn`
    /// is a running turn (the room's own or a lane's), the event names that turn's Agent.
    pub fn push_message(&self, room: RoomId, turn: Option<u64>, message: ChatMessage) {
        self.push_message_with_sync(room, turn, message, None, None, false);
    }

    /// Pushes a committed chat message enriched with monotonic `sync_changes.seq`, optional
    /// optimistic `client_id`, and guest authorship provenance for SSE `v=5` streams.
    pub fn push_message_with_sync(
        &self,
        room: RoomId,
        turn: Option<u64>,
        message: ChatMessage,
        seq: Option<u64>,
        client_id: Option<String>,
        is_guest_authored: bool,
    ) {
        {
            let rooms = self.channels();
            if let Some(entry) = rooms.get(&room) {
                let (agent_id, agent_name) = turn.map_or((None, None), |turn| entry.agent_of(turn));
                entry.send(
                    RoomStreamEvent::Message(Box::new(LiveMessageEvent {
                        seq,
                        room_id: Some(crate::convert::room_to_api(room)),
                        turn,
                        message,
                        agent_id,
                        agent_name,
                        client_id,
                        is_guest_authored,
                    })),
                    false,
                );
            }
        }
        self.bump_room_and_global(room);
    }

    /// Pushes `room`'s queued messages, whole, to v2 room stream subscribers after a change.
    pub fn push_queue(&self, room: RoomId, queued: Vec<opensecond_api::talk::QueuedMessage>) {
        {
            let rooms = self.channels();
            if let Some(entry) = rooms.get(&room) {
                entry.send(RoomStreamEvent::Queue(LiveQueueEvent { queued }), false);
            }
        }
        self.bump_room(room);
    }

    /// Updates `live.context` on an active turn without starting a turn or emitting a v2 snapshot.
    ///
    /// Live SSE clients receive dedicated `event: room_context` frames; updating the watch value
    /// keeps `GET /api/state`'s `live.context` and v1 `/api/live` in sync while a turn is running.
    pub fn set_context_if_working(
        &self,
        room: RoomId,
        context: Option<opensecond_api::room_context::RoomContextUsage>,
    ) {
        let changed = {
            let rooms = self.channels();
            let Some(entry) = rooms.get(&room) else {
                return;
            };
            let mut updated = false;
            entry.watch.send_if_modified(|current| {
                let Some(live) = current.as_mut() else {
                    return false;
                };
                if live.context == context {
                    return false;
                }
                live.context = context;
                updated = true;
                true
            });
            updated
        };
        if changed {
            self.bump_room(room);
        }
    }

    /// Marks the active turn as finished, clearing `now(room)` and broadcasting `turn_end`.
    /// When `turn_id` is given and no longer matches the room's active turn, nothing is cleared.
    pub fn end_turn(
        &self,
        room: RoomId,
        turn_id: Option<u64>,
        reason: TurnEndReason,
        message_id: Option<ApiMessageId>,
    ) {
        let changed = {
            let mut rooms = self.channels();
            let entry = rooms.entry(room).or_default();
            if let Some(tid) = turn_id
                && entry.turn != tid
            {
                return;
            }
            let mut ending = None;
            let mut cleared = false;
            entry.watch.send_if_modified(|current| {
                if current.is_none() {
                    return false;
                }
                ending = current.take();
                cleared = true;
                true
            });
            let mut transitioned = cleared;
            if !entry.ended {
                entry.ended = true;
                transitioned = true;
                entry.seq += 1;
                let seq = entry.seq;
                let (agent_id, agent_name) = attribution(ending.as_ref());
                entry.send(
                    RoomStreamEvent::TurnEnd(LiveTurnEnd {
                        turn: turn_id.unwrap_or(entry.turn),
                        seq,
                        reason,
                        message_id,
                        agent_id,
                        agent_name,
                    }),
                    false,
                );
            }
            transitioned
        };
        if changed {
            self.bump_room_and_global(room);
        }
    }

    /// `room`'s live value now.
    #[must_use]
    pub fn now(&self, room: RoomId) -> Option<Live> {
        self.channels()
            .get(&room)
            .and_then(|channel| channel.watch.borrow().clone())
    }

    /// The live turns of `room`'s other Agents running now, by Agent id.
    #[must_use]
    pub fn lanes(&self, room: RoomId) -> Vec<Live> {
        self.channels()
            .get(&room)
            .map_or_else(Vec::new, RoomLive::lanes)
    }

    /// A receiver of `room`'s live value: its current value, then each change (v1).
    #[must_use]
    pub fn subscribe(&self, room: RoomId) -> watch::Receiver<Option<Live>> {
        self.channels().entry(room).or_default().watch.subscribe()
    }

    /// Current v2 snapshot paired atomically with a broadcast receiver for subsequent events.
    /// The snapshot carries every lane; a stream older than `?v=4` drops them.
    #[must_use]
    pub fn subscribe_v2(&self, room: RoomId) -> (LiveSnapshot, broadcast::Receiver<Streamed>) {
        let mut rooms = self.channels();
        let entry = rooms.entry(room).or_default();
        let rx = entry.broadcast.subscribe();
        let snap = LiveSnapshot {
            seq: entry.seq,
            live: entry.watch.borrow().clone(),
            lanes: entry.lanes(),
        };
        (snap, rx)
    }

    /// Broadcasts a namespaced `plugin_event` SSE frame to active `/api/live` subscribers.
    pub fn publish_plugin_event(&self, event: PluginLiveEvent) {
        self.bump_global();
        drop(self.plugin_events.send(event));
    }

    /// Subscribes to live `plugin_event` broadcasts emitted by microkernel plugins.
    #[must_use]
    pub fn subscribe_plugin_events(&self) -> broadcast::Receiver<PluginLiveEvent> {
        self.plugin_events.subscribe()
    }

    /// Broadcasts a dedicated `onboarding_changed` SSE frame to active `/api/live` subscribers.
    pub fn publish_onboarding_changed(&self, event: OnboardingChangedEvent) {
        self.bump_global();
        drop(self.onboarding_events.send(event));
    }

    /// Subscribes to live `onboarding_changed` broadcasts on `/api/live`.
    #[must_use]
    pub fn subscribe_onboarding_changed(&self) -> broadcast::Receiver<OnboardingChangedEvent> {
        self.onboarding_events.subscribe()
    }

    /// Broadcasts a dedicated `provision` SSE frame to active `/api/live` subscribers.
    pub fn publish_provisioning_progress(&self, event: ProvisionProgressEvent) {
        self.bump_global();
        drop(self.provisioning_events.send(event));
    }

    /// Subscribes to live `provision` broadcasts on `/api/live`.
    #[must_use]
    pub fn subscribe_provisioning_progress(&self) -> broadcast::Receiver<ProvisionProgressEvent> {
        self.provisioning_events.subscribe()
    }

    fn edit(
        &self,
        room: RoomId,
        lane: Option<&str>,
        change: impl FnOnce(&mut Live, Option<&Live>) -> bool,
        event: impl FnOnce(&Live, u64, u64) -> RoomStreamEvent,
    ) -> bool {
        let changed = {
            let mut rooms = self.channels();
            let entry = rooms.entry(room).or_default();
            entry.edit(lane, change, event)
        };
        if changed {
            self.bump_room(room);
        }
        changed
    }

    fn channels(&self) -> MutexGuard<'_, HashMap<RoomId, RoomLive>> {
        // A map of channels: a panic elsewhere cannot leave it half-written.
        self.rooms.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The Agent a live value names, for an event of its turn.
fn attribution(live: Option<&Live>) -> (Option<String>, Option<String>) {
    live.map_or((None, None), |live| {
        (live.agent_id.clone(), live.agent_name.clone())
    })
}

/// Derives sanitized plain human-readable [`ThinkingStep`] lines strictly from explicit
/// [`LivePlanItem`] checklist entries (never from tool events or raw filenames).
#[must_use]
pub(crate) fn live_plan_to_thinking_steps(items: &[LivePlanItem]) -> Vec<ThinkingStep> {
    let tuples: Vec<(&str, &str, Option<&str>, &str)> = items
        .iter()
        .map(|item| {
            (
                item.id.as_str(),
                item.title.as_str(),
                item.active_label.as_deref(),
                item.status.as_str(),
            )
        })
        .collect();
    opensecond_core::live_delivery::thinking_steps_from_live_plan(&tuples)
        .into_iter()
        .map(|step| ThinkingStep {
            id: step.id,
            label: step.label,
            state: ThinkingStepState::from(step.state.as_str()),
        })
        .collect()
}

/// The `step` event of a changed live value.
fn step_event(live: &Live, turn: u64, seq: u64) -> RoomStreamEvent {
    let (agent_id, agent_name) = attribution(Some(live));
    RoomStreamEvent::Step(LiveStepEvent {
        turn,
        seq,
        doing: live.doing.clone(),
        steps: live.steps.clone(),
        groups: live.groups.clone(),
        agent_id,
        agent_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    use opensecond_api::live::LivePlanStatus;

    fn working(step: &str) -> Live {
        Live {
            text: String::new(),
            doing: Some(step.to_owned()),
            steps: Vec::new(),
            ..Live::default()
        }
    }

    #[tokio::test]
    async fn subscribers_see_the_current_value_then_changes() {
        let hub = LiveHub::default();
        let room = RoomId::MAIN;
        assert_eq!(hub.now(room), None);
        hub.set(room, Some(working("Reading")));
        let mut live = hub.subscribe(room);
        assert_eq!(*live.borrow_and_update(), Some(working("Reading")));
        hub.set(room, None);
        live.changed().await.unwrap();
        assert_eq!(*live.borrow_and_update(), None);
        assert_eq!(hub.now(room), None);
    }

    #[tokio::test]
    async fn setting_the_same_value_again_is_not_a_change() {
        let hub = LiveHub::default();
        let mut live = hub.subscribe(RoomId::MAIN);
        live.borrow_and_update();
        hub.set(RoomId::MAIN, None);
        assert!(!live.has_changed().unwrap());
        hub.set(RoomId::MAIN, Some(working("Reading")));
        assert!(live.has_changed().unwrap());
    }

    #[test]
    fn rooms_are_apart() {
        let hub = LiveHub::default();
        hub.set(RoomId::new(2), Some(working("Elsewhere")));
        assert_eq!(hub.now(RoomId::MAIN), None);
        assert_eq!(hub.now(RoomId::new(2)), Some(working("Elsewhere")));
    }

    #[tokio::test]
    async fn v2_stream_tracks_turn_deltas_and_end_atomically() {
        let hub = LiveHub::default();
        let room = RoomId::MAIN;
        let turn = hub.begin_turn(
            room,
            ApiTimestamp::from("2026-11-30T22:00:00Z".to_owned()),
            Some("Thinking…".to_owned()),
        );
        let (snap, mut rx) = hub.subscribe_v2(room);
        assert_eq!(snap.live.as_ref().and_then(|l| l.turn), Some(turn));
        hub.push_delta(room, true, "Hello");
        hub.push_delta(room, false, " world");
        hub.push_think(room, true, "Checking", Some("Checking".to_owned()));
        assert_eq!(
            hub.now(room).and_then(|l| l.thinking_heading).as_deref(),
            Some("Checking")
        );
        hub.push_plan(
            room,
            Some("acp_steps".to_owned()),
            &[LivePlanItem {
                id: "1".to_owned(),
                title: "Check logs".to_owned(),
                status: LivePlanStatus::Done,
                active_label: None,
            }],
        );
        assert_eq!(hub.now(room).unwrap().plan.len(), 1);
        hub.end_turn(room, Some(turn), TurnEndReason::NoReply, None);

        assert!(matches!(
            rx.recv().await.unwrap().event,
            RoomStreamEvent::Delta(d) if d.start && d.text == "Hello"
        ));
        assert!(matches!(
            rx.recv().await.unwrap().event,
            RoomStreamEvent::Delta(d) if !d.start && d.text == " world"
        ));
        assert!(matches!(
            rx.recv().await.unwrap().event,
            RoomStreamEvent::Think(t) if t.start && t.text == "Checking"
        ));
        assert!(matches!(
            rx.recv().await.unwrap().event,
            RoomStreamEvent::Plan(p) if p.items.len() == 1
        ));
        assert!(matches!(
            rx.recv().await.unwrap().event,
            RoomStreamEvent::TurnEnd(e) if e.turn == turn && e.reason == TurnEndReason::NoReply
        ));
        assert_eq!(hub.now(room), None);
    }

    fn at() -> ApiTimestamp {
        ApiTimestamp::from("2026-12-16T09:00:00Z".to_owned())
    }

    #[tokio::test]
    async fn the_rooms_own_turn_names_its_agent_in_every_event() {
        let hub = LiveHub::default();
        let room = RoomId::new(4);
        let (_, mut rx) = hub.subscribe_v2(room);
        let main = LiveAgent::new("main", Some("Your assistant".to_owned()));
        let turn = hub.begin_turn_as(room, at(), Some("Thinking".to_owned()), Some(&main));
        hub.push_think(room, true, "Weighing options", None);
        hub.push_doing(room, "Reading files".to_owned());
        hub.push_delta(room, true, "Done");
        hub.end_turn(room, Some(turn), TurnEndReason::Replied, None);

        let now = |live: &Live| (live.agent_id.clone(), live.agent_name.clone());
        let named = (Some("main".to_owned()), Some("Your assistant".to_owned()));
        let mut seen = 0;
        while let Ok(item) = rx.try_recv() {
            assert!(!item.lane, "the room's own turn is never a lane");
            let attributed = match item.event {
                RoomStreamEvent::Snapshot(snap) => now(snap.live.as_ref().unwrap()),
                RoomStreamEvent::Think(e) => (e.agent_id, e.agent_name),
                RoomStreamEvent::Step(e) => (e.agent_id, e.agent_name),
                RoomStreamEvent::Delta(e) => (e.agent_id, e.agent_name),
                RoomStreamEvent::TurnEnd(e) => (e.agent_id, e.agent_name),
                other => panic!("unexpected {other:?}"),
            };
            assert_eq!(attributed, named);
            seen += 1;
        }
        assert_eq!(seen, 5);
        assert_eq!(hub.now(room), None);

        // A step said before the next turn begins (reading new messages) names the Agent too.
        hub.push_doing(room, "Reading your new messages".to_owned());
        assert_eq!(hub.now(room).unwrap().agent_id.as_deref(), Some("main"));
    }

    #[tokio::test]
    async fn parallel_agents_keep_apart_live_turns_in_one_room() {
        let hub = LiveHub::default();
        let room = RoomId::new(9);
        let main = LiveAgent::new("main", None);
        let analyst = LiveAgent::new("analyst", Some("Research Analyst".to_owned()));
        let ops = LiveAgent::new("release-ops", Some("Release Ops".to_owned()));

        let own = hub.begin_turn_as(room, at(), Some("Thinking".to_owned()), Some(&main));
        let a = hub.begin_lane_turn(room, &analyst, at(), Some("Thinking".to_owned()));
        let b = hub.begin_lane_turn(room, &ops, at(), Some("Thinking".to_owned()));
        assert_eq!(
            BTreeSet::from([own, a, b]).len(),
            3,
            "turn ids are unique per room"
        );
        let (snap, mut rx) = hub.subscribe_v2(room);
        assert_eq!(snap.lanes.len(), 2);

        hub.push_doing_in(room, Some("analyst"), "Reading files".to_owned());
        hub.push_doing_in(room, Some("release-ops"), "Verifying build".to_owned());
        hub.push_delta_in(room, Some("analyst"), true, "Found three");
        hub.push_think_in(room, Some("release-ops"), true, "Checking CI", None);
        hub.push_doing(room, "Writing".to_owned());

        let lanes = hub.lanes(room);
        let by = |id: &str| {
            lanes
                .iter()
                .find(|l| l.agent_id.as_deref() == Some(id))
                .unwrap()
        };
        assert_eq!(by("analyst").doing.as_deref(), Some("Reading files"));
        assert_eq!(by("analyst").text, "Found three");
        assert_eq!(by("analyst").thinking, None);
        assert_eq!(by("release-ops").doing.as_deref(), Some("Verifying build"));
        assert_eq!(by("release-ops").thinking.as_deref(), Some("Checking CI"));
        assert_eq!(by("release-ops").text, "");
        let own_live = hub.now(room).unwrap();
        assert_eq!(own_live.doing.as_deref(), Some("Writing"));
        assert_eq!(
            own_live.text, "",
            "a lane's reply never leaks into the own turn"
        );
        assert_eq!(own_live.agent_id.as_deref(), Some("main"));

        let mut events = Vec::new();
        while let Ok(item) = rx.try_recv() {
            events.push(item);
        }
        assert_eq!(events.len(), 5);
        assert!(matches!(
            &events[0],
            Streamed { lane: true, event: RoomStreamEvent::Step(e) }
                if e.turn == a && e.agent_name.as_deref() == Some("Research Analyst")
        ));
        assert!(matches!(
            &events[1],
            Streamed { lane: true, event: RoomStreamEvent::Step(e) }
                if e.turn == b && e.agent_id.as_deref() == Some("release-ops")
        ));
        assert!(matches!(
            &events[2],
            Streamed { lane: true, event: RoomStreamEvent::Delta(e) } if e.turn == a
        ));
        assert!(matches!(
            &events[3],
            Streamed { lane: true, event: RoomStreamEvent::Think(e) } if e.turn == b
        ));
        assert!(matches!(
            &events[4],
            Streamed { lane: false, event: RoomStreamEvent::Step(e) } if e.turn == own
        ));

        // A stale end (an older turn id) leaves the lane running; the right one ends only it.
        hub.end_lane_turn(room, "analyst", own, TurnEndReason::Replied, None);
        assert_eq!(hub.lanes(room).len(), 2);
        hub.end_lane_turn(room, "analyst", a, TurnEndReason::Replied, None);
        assert_eq!(hub.lanes(room).len(), 1);
        assert!(
            hub.now(room).is_some(),
            "ending a lane leaves the own turn running"
        );
        assert!(matches!(
            rx.try_recv().unwrap(),
            Streamed { lane: true, event: RoomStreamEvent::TurnEnd(e) }
                if e.turn == a && e.agent_id.as_deref() == Some("analyst")
        ));
        // A step after its lane ended starts nothing.
        hub.push_doing_in(room, Some("analyst"), "Late".to_owned());
        assert_eq!(hub.lanes(room).len(), 1);
        assert!(rx.try_recv().is_err());

        // Ending the own turn leaves the other lane running.
        hub.end_turn(room, Some(own), TurnEndReason::Replied, None);
        assert_eq!(hub.now(room), None);
        assert_eq!(hub.lanes(room).len(), 1);
        let (snap, _) = hub.subscribe_v2(room);
        assert_eq!(snap.live, None);
        assert_eq!(snap.lanes[0].agent_id.as_deref(), Some("release-ops"));
    }

    #[test]
    fn a_new_own_turn_never_reuses_a_lane_turn_id() {
        let hub = LiveHub::default();
        let room = RoomId::new(2);
        let analyst = LiveAgent::new("analyst", None);
        let a = hub.begin_lane_turn(room, &analyst, at(), None);
        let own = hub.begin_turn(room, at(), None);
        let b = hub.begin_lane_turn(room, &analyst, at(), None);
        assert!(a < own && own < b, "{a} {own} {b}");
        assert_eq!(
            hub.lanes(room).len(),
            1,
            "a lane restarted replaces its old turn"
        );
    }

    #[tokio::test]
    async fn set_context_if_working_respects_idle_and_avoids_duplicate_v2_snapshot() {
        let hub = LiveHub::default();
        let room = RoomId::MAIN;
        let ctx = opensecond_api::room_context::RoomContextUsage {
            used_tokens: 1_200,
            max_tokens: 200_000,
            percent: 1,
            input_tokens: Some(1_200),
            cache_read_tokens: None,
            cache_write_tokens: None,
            model: Some("claude-opus-5-5".to_owned()),
            estimated: false,
            compacted_at: None,
            updated_at: ApiTimestamp::from("2026-12-03T12:00:00.000Z".to_owned()),
        };

        // Never flips an idle room into working.
        hub.set_context_if_working(room, Some(ctx.clone()));
        assert_eq!(hub.now(room), None);

        let turn = hub.begin_turn(
            room,
            ApiTimestamp::from("2026-12-03T12:00:00.000Z".to_owned()),
            Some("Thinking".to_owned()),
        );
        let (snap, mut rx) = hub.subscribe_v2(room);
        assert_eq!(snap.live.as_ref().and_then(|l| l.context.as_ref()), None);

        hub.set_context_if_working(room, Some(ctx.clone()));
        assert_eq!(hub.now(room).unwrap().context, Some(ctx));
        assert!(rx.try_recv().is_err());

        hub.end_turn(room, Some(turn), TurnEndReason::NoReply, None);
        assert!(matches!(
            rx.recv().await.unwrap().event,
            RoomStreamEvent::TurnEnd(e) if e.turn == turn
        ));
    }
}
