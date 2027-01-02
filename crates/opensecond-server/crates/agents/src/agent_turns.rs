//! Multi-agent turns over `opensecond-agent-turn` (ADR 0045 Section 4): who answers a message in a
//! Scope, on which session lane, with which slice of unread messages, and when Agents must stop
//! answering each other.
//!
//! The router itself (`opensecond_agent_turn::TurnRouter`) is zero-I/O. This service feeds it what it
//! reads: the Scope ([`opensecond_server_chat::scopes`]), its effective roster (with each configured Agent's
//! session scope), the message log with who wrote what at which hop (`message_hops`) and whom
//! each message `@mention`s, and the `listen` verdicts. It keeps the read cursors in
//! `agent_cursors` (restored into the router on first use, so a restart loses nothing: a turn
//! cut off by it leaves its cursor where it was and the next slice repeats it), writes the thread
//! guests a person's mention lets in, and turns the router's lanes into [`ExecutionLaneKey`]s, the
//! keys the engines' sessions are kept under.
//!
//! The room's own Agent keeps answering through the room's turn pipeline (`TalkService`): its
//! lane is [`opensecond_core::execution::ExecutionLaneKey::DirectDm`], whose session is the room's own (same kept-session key and
//! same prefix ledger lane as before Scopes had rosters). Every other Agent runs on its own lane.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures_util::future::BoxFuture;
use opensecond_agent_turn as turns;
use opensecond_core::agents::turn_taking::{self, ChannelContext, ChannelMember, SliceLine};
use opensecond_core::agents::{Agent, AgentId, DEFAULT_NAME};
use opensecond_core::execution::ExecutionLaneKey;
use opensecond_core::message::{Author, HistoryQuery, Message};
use opensecond_core::scope::{
    AgentMode, LanePolicy, RosterEntry, ScopeLifetime, ScopeMeta, ScopeRole, Visibility,
};
use opensecond_core::{Clock, MessageId, RoomId, SpaceId};
use opensecond_db::{AgentStore, Database, DbError, MessageStore, RoomStore};

pub use opensecond_core::agents::turn_taking::{SMART_THRESHOLD, mentions};

use opensecond_server_chat::scopes::{ScopeService, ScopeSnapshot};

/// The person every person's message is from, as the router names them.
const OWNER_PERSON: &str = "owner";

/// How long a `listen` Agent's relevance gate waits for Perceive's reading of a message.
const LISTEN_WAIT: Duration = Duration::from_secs(90);

/// Helper constructing the DM lane key for `room` (preserving legacy `room:<id>` ledger key).
#[must_use]
pub const fn direct_dm_lane(room: RoomId, agent: AgentId) -> ExecutionLaneKey {
    ExecutionLaneKey::DirectDm {
        room_id: room,
        agent_id: agent,
    }
}

/// Owned focus signal handed to the `listen` relevance gate without coupling to a plugin crate.
#[derive(Clone, Debug, PartialEq)]
pub struct SmartFocusSignal {
    /// Whether the classifier accepted the turn.
    pub accepted: bool,
    /// Calibrated confidence score in `0.0..=1.0`.
    pub confidence: f64,
    /// Optional dialogue act label.
    pub dialogue_act: Option<String>,
    /// Topic cues extracted from the turn.
    pub topic_cues: Vec<String>,
}

/// Read-only signal source supplying [`SmartFocusSignal`] readings for `listen` Agents.
pub trait FocusSignalFeed: fmt::Debug + Send + Sync {
    /// Returns an already-computed signal for `message`, if available.
    fn peek(&self, message: MessageId) -> Option<SmartFocusSignal>;

    /// Whether this feed can actively observe an unseen message.
    fn can_observe(&self) -> bool;

    /// Requests observation of `message` in `room` and waits up to `timeout` for a signal.
    fn observe_and_wait(
        &self,
        room: RoomId,
        message: MessageId,
        created_at: jiff::Timestamp,
        timeout: Duration,
    ) -> BoxFuture<'_, Option<SmartFocusSignal>>;
}

fn smart_signal(signal: &SmartFocusSignal) -> turn_taking::SmartSignal<'_> {
    turn_taking::SmartSignal {
        accepted: signal.accepted,
        confidence: signal.confidence,
        dialogue_act: signal.dialogue_act.as_deref(),
        topic_cues: &signal.topic_cues,
    }
}

/// The Smart (`listen`) relevance gate for `agent` on a message with `text`: delegates to
/// [`turn_taking::is_smart_relevant`].
#[must_use]
pub fn smart_verdict(
    agent: &Agent,
    text: &str,
    signal: Option<&SmartFocusSignal>,
) -> turns::ListenVerdict {
    let smart = signal.map(smart_signal);
    if turn_taking::is_smart_relevant(agent, text, smart.as_ref()) {
        turns::ListenVerdict::Respond
    } else {
        turns::ListenVerdict::Quiet
    }
}

/// Why turn routing failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AgentTurnError {
    /// The database failed.
    #[error(transparent)]
    Db(#[from] DbError),
    /// An id didn't fit the router's rules.
    #[error(transparent)]
    Id(#[from] turns::IdError),
    /// The router refused the request.
    #[error(transparent)]
    Route(#[from] turns::RouteError),
}

/// One turn to start on a lane that is not the room's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneStart {
    /// The Scope the turn answers in.
    pub room: RoomId,
    /// Its session's lane.
    pub lane: ExecutionLaneKey,
    /// The router's lane, to end the turn with.
    pub key: turns::LaneKey,
    /// The Agent.
    pub agent: AgentId,
    /// The messages it reads, oldest first; the last is the trigger.
    pub slice: Vec<Message>,
    /// The line for older unread messages left out, if any.
    pub elided: Option<String>,
    /// The trigger.
    pub trigger: Message,
    /// The hop its reply carries.
    pub reply_hop: u32,
}

/// The room's own Agent's unread delta slice for a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnSlice {
    /// Unread messages oldest first; the last is the trigger.
    pub slice: Vec<Message>,
    /// Line noting older unread messages skipped, if any.
    pub elided: Option<String>,
    /// Hop its reply carries.
    pub reply_hop: u32,
}

/// What routing one message decided.
#[derive(Clone, Debug, Default)]
pub struct Routed {
    /// Whether the room's own Agent answers it (on the room's own turn pipeline).
    pub own_answers: bool,
    /// The own Agent's unread delta slice when its lane started immediately.
    pub own_slice: Option<OwnSlice>,
    /// Turns to start on other lanes.
    pub starts: Vec<LaneStart>,
    /// Lines for the person: an Agent mentioned outside the Channel, to add first.
    pub asks: Vec<String>,
    /// Whether to show [`turns::AGENTS_PAUSED_LINE`].
    pub pause_line: bool,
    /// `listen` Agents whose relevance is to be read when Perceive has read the message.
    pub listening: Vec<AgentId>,
    /// Cached scope snapshot loaded during routing so downstream turn setup avoids re-querying.
    pub scope_snapshot: Option<Arc<ScopeSnapshot>>,
}

impl PartialEq for Routed {
    fn eq(&self, other: &Self) -> bool {
        self.own_answers == other.own_answers
            && self.own_slice == other.own_slice
            && self.starts == other.starts
            && self.asks == other.asks
            && self.pause_line == other.pause_line
            && self.listening == other.listening
    }
}

impl Eq for Routed {}

impl Routed {
    /// The own Agent answers alone, as a room without a roster does.
    #[must_use]
    pub fn own_only() -> Self {
        Self {
            own_answers: true,
            ..Self::default()
        }
    }
}

/// Routes turns between the Agents of a Scope.
#[derive(Clone, Debug)]
pub struct AgentTurns {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    router: tokio::sync::Mutex<Router>,
    scopes: ScopeService,
    messages: MessageStore,
    agents: AgentStore,
    rooms: RoomStore,
    perceive: OnceLock<Arc<dyn FocusSignalFeed>>,
    clock: Arc<dyn Clock>,
}

#[derive(Debug, Default)]
struct Router {
    router: turns::TurnRouter,
    restored: bool,
}

/// What one routing request reads.
struct Request {
    context: turns::ScopeContext,
    roster: turns::Roster,
    log: Vec<turns::MessageMeta>,
    messages: BTreeMap<MessageId, Message>,
    own: AgentId,
    agents: Vec<Agent>,
    entries: Vec<RosterEntry>,
    meta: ScopeMeta,
    sticky_override: Option<AgentId>,
}

impl AgentTurns {
    /// A router over `db`.
    #[must_use]
    pub fn new(db: &Database, clock: Arc<dyn Clock>) -> Self {
        Self {
            inner: Arc::new(Inner {
                router: tokio::sync::Mutex::new(Router::default()),
                scopes: ScopeService::new(db, Arc::clone(&clock)),
                messages: db.messages(),
                agents: db.agents(),
                rooms: db.rooms(),
                perceive: OnceLock::new(),
                clock,
            }),
        }
    }

    /// Reads `listen` verdicts from a focus signal feed (without taking signals off it).
    pub fn use_perceive(&self, feed: Arc<dyn FocusSignalFeed>) {
        drop(self.inner.perceive.set(feed));
    }

    /// Drops cached router state so deleted rooms are reloaded cleanly from `agent_cursors` on
    /// the next routing call.
    pub async fn forget_room(&self, _room: RoomId) {
        let mut state = self.inner.router.lock().await;
        state.router = turns::TurnRouter::default();
        state.restored = false;
    }

    /// The Scopes.
    #[must_use]
    pub fn scopes(&self) -> &ScopeService {
        &self.inner.scopes
    }

    /// Routes `trigger`, a message just written in `room` (a person's, or an Agent's reply).
    ///
    /// # Errors
    ///
    /// [`AgentTurnError`].
    pub async fn route(&self, room: RoomId, trigger: &Message) -> Result<Routed, AgentTurnError> {
        let active_speaker = if trigger.author == Author::User {
            self.inner.rooms.active_speaker(room).await?
        } else {
            None
        };
        let mut snapshot = self.inner.scopes.snapshot().await?;
        let Some(mut request) = self
            .request_with_speaker(&snapshot, room, trigger, active_speaker.as_deref())
            .await?
        else {
            return Ok(Routed::own_only());
        };
        let mut state = self.restored().await?;
        let verdicts = Self::quick_verdicts(&request, trigger);
        let smart_winner_selected = !verdicts.is_empty();
        let routing = state.router.route(&turns::TurnRequest {
            scope: &request.context,
            roster: &request.roster,
            log: &request.log,
            trigger: turns::MessageId::new(id_of(trigger.id)),
            verdicts: &verdicts,
        })?;
        drop(state);
        let (mut routed, added_same_space) = self
            .decided_inner(
                &request,
                room,
                trigger,
                &routing,
                true,
                smart_winner_selected,
            )
            .await?;
        if added_same_space {
            let prior_asks = std::mem::take(&mut routed.asks);
            snapshot = self.inner.scopes.snapshot().await?;
            if let Some(reloaded) = self
                .request_with_speaker(&snapshot, room, trigger, active_speaker.as_deref())
                .await?
            {
                request = reloaded;
                let mut state = self.restored().await?;
                let verdicts = Self::quick_verdicts(&request, trigger);
                let smart_winner_selected = !verdicts.is_empty();
                let routing = state.router.route(&turns::TurnRequest {
                    scope: &request.context,
                    roster: &request.roster,
                    log: &request.log,
                    trigger: turns::MessageId::new(id_of(trigger.id)),
                    verdicts: &verdicts,
                })?;
                drop(state);
                let (mut second, _) = self
                    .decided_inner(
                        &request,
                        room,
                        trigger,
                        &routing,
                        false,
                        smart_winner_selected,
                    )
                    .await?;
                for ask in prior_asks {
                    if !second.asks.contains(&ask) {
                        second.asks.push(ask);
                    }
                }
                routed = second;
            }
        }
        self.update_sticky_speaker(room, trigger, &request, active_speaker.as_deref())
            .await;
        routed.scope_snapshot = Some(Arc::new(snapshot));
        Ok(routed)
    }

    async fn update_sticky_speaker(
        &self,
        room: RoomId,
        trigger: &Message,
        request: &Request,
        current_sticky: Option<&str>,
    ) {
        if trigger.author != Author::User || !supports_sticky_speaker(room, &request.meta) {
            return;
        }
        let known: Vec<(AgentId, String)> = request
            .agents
            .iter()
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect();
        let explicit = mentions(&trigger.text, &known);
        let handback = mentions_default_handback(&trigger.text);
        if handback {
            if current_sticky.is_some()
                && let Err(error) = self.inner.rooms.set_active_speaker(room, None).await
            {
                tracing::warn!(%room, %error, "failed clearing sticky active speaker");
            }
            return;
        }
        let next_sticky = explicit.into_iter().find(|id| {
            !id.is_main()
                && request.agents.iter().any(|a| a.id == *id && a.enabled)
                && agent_id(id).is_ok_and(|tid| request.roster.contains(&tid))
        });
        if let Some(target) = next_sticky
            && current_sticky != Some(target.as_str())
            && let Err(error) = self
                .inner
                .rooms
                .set_active_speaker(room, Some(target.as_str()))
                .await
        {
            tracing::warn!(%room, agent = %target, %error, "failed setting sticky active speaker");
        }
    }

    /// Resumes the room's own Agent lane for a queued trigger and returns its unread slice, if it
    /// started.
    ///
    /// # Errors
    ///
    /// [`AgentTurnError`].
    pub async fn resume_own(
        &self,
        room: RoomId,
        trigger: &Message,
    ) -> Result<Option<OwnSlice>, AgentTurnError> {
        let snapshot = self.inner.scopes.snapshot().await?;
        let Some(request) = self.request(&snapshot, room, trigger).await? else {
            return Ok(None);
        };
        let own = agent_id(&request.own)?;
        let routing = {
            let mut state = self.restored().await?;
            state.router.resume(
                &turns::TurnRequest {
                    scope: &request.context,
                    roster: &request.roster,
                    log: &request.log,
                    trigger: turns::MessageId::new(id_of(trigger.id)),
                    verdicts: &turns::ListenVerdicts::new(),
                },
                &own,
            )?
        };
        Ok(self
            .decided(&request, room, trigger, &routing, false, false)
            .await?
            .own_slice)
    }

    /// Returns the shared-channel roster and turn-taking prompt block when `room` has more than
    /// one enabled agent, or `None` for single-agent rooms.
    ///
    /// # Errors
    ///
    /// [`AgentTurnError`].
    pub async fn channel_context(
        &self,
        room: RoomId,
        self_agent: &AgentId,
        room_name: &str,
    ) -> Result<Option<String>, AgentTurnError> {
        let snapshot = self.inner.scopes.snapshot().await?;
        Ok(self.channel_context_from_snapshot(&snapshot, room, self_agent, room_name))
    }

    /// Pure [`Self::channel_context`] helper reusing an already loaded [`ScopeSnapshot`].
    #[must_use]
    pub fn channel_context_from_snapshot(
        &self,
        snapshot: &ScopeSnapshot,
        room: RoomId,
        self_agent: &AgentId,
        room_name: &str,
    ) -> Option<String> {
        let meta = snapshot.metas.get(&room);
        let is_ongoing_channel = meta.is_some_and(ScopeMeta::is_ongoing);
        let group_brief = meta.and_then(|m| m.group_brief.clone());
        let group_brief_version = meta.map_or(0, |m| m.group_brief_version);
        let group_brief_updated_by = meta.and_then(|m| m.group_brief_updated_by.clone());
        let lead_agent_id = meta.and_then(|m| m.lead_agent_id.as_ref());
        let mut seen = BTreeSet::new();
        let mut members = Vec::new();
        for entry in snapshot.roster(room) {
            if !seen.insert(entry.agent.clone()) {
                continue;
            }
            let name = match snapshot.agents.get(&entry.agent) {
                Some(agent) if !agent.enabled => continue,
                Some(agent) => agent.name.clone(),
                None if entry.agent == AgentId::MAIN => DEFAULT_NAME.to_owned(),
                None => continue,
            };
            let is_lead = lead_agent_id == Some(&entry.agent);
            members.push(ChannelMember {
                id: entry.agent,
                name,
                mode: entry.mode,
                is_lead,
            });
        }
        turn_taking::format_channel_context(&ChannelContext {
            room_name: room_name.to_owned(),
            is_ongoing_channel,
            self_agent: self_agent.clone(),
            members,
            group_brief,
            group_brief_version,
            group_brief_updated_by,
        })
    }

    /// Ends the turn on `key` with `outcome`: moves (and keeps) the Agent's cursor for a reply or
    /// `NO_REPLY`, and routes the messages that arrived while it ran. Returns the turns to start.
    ///
    /// # Errors
    ///
    /// [`AgentTurnError`].
    pub async fn finish(
        &self,
        key: &turns::LaneKey,
        outcome: turns::TurnOutcome,
    ) -> Result<Vec<LaneStart>, AgentTurnError> {
        let finished = {
            let mut state = self.restored().await?;
            match state.router.finish_turn(key, outcome) {
                Ok(finished) => finished,
                Err(_) => return Ok(Vec::new()),
            }
        };
        let room = room_of(&finished.turn.scope);
        if finished.cursor_moved {
            self.keep_cursor(room, &finished.turn.agent, finished.turn.through)
                .await?;
        }
        let mut starts = Vec::new();
        let snapshot = self.inner.scopes.snapshot().await?;
        for pending in finished.pending {
            let pending_room = room_of(&pending.scope);
            let Some(trigger) = self
                .inner
                .messages
                .get(MessageId::new(
                    i64::try_from(pending.trigger.get()).unwrap_or(i64::MAX),
                ))
                .await?
            else {
                continue;
            };
            let Some(request) = self.request(&snapshot, pending_room, &trigger).await? else {
                continue;
            };
            let routing = {
                let mut state = self.restored().await?;
                state.router.resume(
                    &turns::TurnRequest {
                        scope: &request.context,
                        roster: &request.roster,
                        log: &request.log,
                        trigger: pending.trigger,
                        verdicts: &turns::ListenVerdicts::new(),
                    },
                    &finished.turn.agent,
                )?
            };
            starts.extend(
                self.decided(&request, pending_room, &trigger, &routing, false, false)
                    .await?
                    .starts,
            );
        }
        Ok(starts)
    }

    /// Ends the room's own Agent's turn in `room` (run by the room's own pipeline) with
    /// `outcome`, keeping its cursor without auto-resuming own-lane pending triggers (those are
    /// owned by the room pipeline).
    ///
    /// # Errors
    ///
    /// [`AgentTurnError`].
    pub async fn finish_own(
        &self,
        room: RoomId,
        trigger: MessageId,
        outcome: turns::TurnOutcome,
    ) -> Result<(), AgentTurnError> {
        let snapshot = self.inner.scopes.snapshot().await?;
        let own = agent_id(&snapshot.primary_agent(room).unwrap_or(AgentId::MAIN))?;
        let scope = scope_id(room)?;
        let (lane, finished) = {
            let mut state = self.restored().await?;
            let lane = state
                .router
                .lanes()
                .busy()
                .find(|(_, turn)| turn.scope == scope && turn.agent == own)
                .map(|(lane, _)| lane.clone());
            let finished = lane
                .as_ref()
                .and_then(|l| state.router.finish_turn(l, outcome).ok());
            (lane, finished)
        };
        if let Some(finished) = finished {
            if finished.cursor_moved {
                self.keep_cursor(room, &finished.turn.agent, finished.turn.through)
                    .await?;
            }
        } else if lane.is_none()
            && matches!(
                outcome,
                turns::TurnOutcome::Replied | turns::TurnOutcome::NoReply
            )
        {
            let through = turns::MessageId::new(id_of(trigger));
            {
                let mut state = self.restored().await?;
                state.router.mark_seen(&scope, &own, through);
            }
            self.keep_cursor(room, &own, through).await?;
        }
        Ok(())
    }

    /// Reads Perceive's verdict on `trigger` for `room`'s `listen` Agents in `agents` and
    /// routes at most the single best-matching one. Returns the turns to start.
    ///
    /// # Errors
    ///
    /// [`AgentTurnError`].
    pub async fn listen(
        &self,
        room: RoomId,
        trigger: &Message,
        agents: &[AgentId],
    ) -> Result<Vec<LaneStart>, AgentTurnError> {
        if trigger.author != Author::User
            || agents.is_empty()
            || turn_taking::is_low_signal_message(&trigger.text)
        {
            return Ok(Vec::new());
        }
        let Some(feed) = self.inner.perceive.get() else {
            return Ok(Vec::new());
        };
        let signal = if let Some(existing) = feed.peek(trigger.id) {
            Some(existing)
        } else if feed.can_observe() {
            feed.observe_and_wait(room, trigger.id, trigger.created_at, LISTEN_WAIT)
                .await
        } else {
            None
        };
        let snapshot = self.inner.scopes.snapshot().await?;
        let Some(request) = self.request(&snapshot, room, trigger).await? else {
            return Ok(Vec::new());
        };
        let candidates: Vec<&Agent> = request
            .agents
            .iter()
            .filter(|agent| agent.enabled && agents.contains(&agent.id))
            .collect();
        let smart = signal.as_ref().map(smart_signal);
        let Some(winner) =
            turn_taking::select_smart_winner(&candidates, &trigger.text, smart.as_ref())
        else {
            return Ok(Vec::new());
        };
        let winner_id = agent_id(&winner)?;
        let verdicts =
            turns::ListenVerdicts::from([(winner_id.clone(), turns::ListenVerdict::Respond)]);
        let routing = {
            let mut state = self.restored().await?;
            state.router.resume(
                &turns::TurnRequest {
                    scope: &request.context,
                    roster: &request.roster,
                    log: &request.log,
                    trigger: turns::MessageId::new(id_of(trigger.id)),
                    verdicts: &verdicts,
                },
                &winner_id,
            )?
        };
        Ok(self
            .decided(&request, room, trigger, &routing, false, true)
            .await?
            .starts)
    }

    /// Marks everything in `room` up to now as seen by `agent`, which just joined it: it should
    /// not read the history as unread.
    ///
    /// # Errors
    ///
    /// [`AgentTurnError`].
    pub async fn joined(&self, room: RoomId, agent: &AgentId) -> Result<(), AgentTurnError> {
        let latest = self.inner.messages.latest_page(room, 1).await?;
        let Some(last) = latest.messages.last() else {
            return Ok(());
        };
        {
            let mut state = self.restored().await?;
            state.router.mark_seen(
                &scope_id(room)?,
                &agent_id(agent)?,
                turns::MessageId::new(id_of(last.id)),
            );
        }
        self.keep_cursor(
            room,
            &agent_id(agent)?,
            turns::MessageId::new(id_of(last.id)),
        )
        .await
    }

    /// Sets `agent`'s read cursor in `room` to `cutoff` (when provided) so earlier messages are
    /// treated as already passed.
    ///
    /// # Errors
    ///
    /// [`AgentTurnError`].
    pub async fn joined_at_cutoff(
        &self,
        room: RoomId,
        agent: &AgentId,
        cutoff: Option<MessageId>,
    ) -> Result<(), AgentTurnError> {
        let Some(cutoff_id) = cutoff else {
            return Ok(());
        };
        let t_agent = agent_id(agent)?;
        let t_msg = turns::MessageId::new(id_of(cutoff_id));
        {
            let mut state = self.restored().await?;
            state.router.mark_seen(&scope_id(room)?, &t_agent, t_msg);
        }
        self.keep_cursor(room, &t_agent, t_msg).await
    }

    /// Clears `agent`'s persisted read cursor in `room` and invalidates cached router state so
    /// newly shared past messages are visible on the next turn.
    ///
    /// # Errors
    ///
    /// [`AgentTurnError`].
    pub async fn reset_cursor(&self, room: RoomId, agent: &AgentId) -> Result<(), AgentTurnError> {
        self.inner.scopes.store().clear_cursor(room, agent).await?;
        self.forget_room(room).await;
        Ok(())
    }

    /// The hop a reply to `trigger` carries: one more than the trigger's.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn reply_hop(&self, trigger: MessageId) -> Result<u32, DbError> {
        let hop = self
            .inner
            .scopes
            .store()
            .hops(&[trigger])
            .await?
            .get(&trigger)
            .map_or(0, |(_, hop)| *hop);
        Ok(turns::reply_hop(hop))
    }

    /// Records that `agent` wrote `message` at `hop`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn record_hop(
        &self,
        message: MessageId,
        agent: &AgentId,
        hop: u32,
    ) -> Result<(), DbError> {
        self.inner
            .scopes
            .store()
            .record_hop(message, agent, hop)
            .await
    }

    /// The router, with the kept cursors restored the first time.
    async fn restored(&self) -> Result<tokio::sync::MutexGuard<'_, Router>, AgentTurnError> {
        let mut state = self.inner.router.lock().await;
        if !state.restored {
            for (room, agent, through) in self.inner.scopes.store().cursors().await? {
                state.router.mark_seen(
                    &scope_id(room)?,
                    &agent_id(&agent)?,
                    turns::MessageId::new(id_of(through)),
                );
            }
            state.restored = true;
        }
        Ok(state)
    }

    async fn keep_cursor(
        &self,
        room: RoomId,
        agent: &turns::AgentId,
        through: turns::MessageId,
    ) -> Result<(), AgentTurnError> {
        let Ok(agent) = AgentId::parse(agent.as_str()) else {
            return Ok(());
        };
        self.inner
            .scopes
            .store()
            .advance_cursor(
                room,
                &agent,
                MessageId::new(i64::try_from(through.get()).unwrap_or(i64::MAX)),
                self.inner.clock.now(),
            )
            .await?;
        Ok(())
    }

    /// Everything the router reads about `trigger` in `room`; none for a room it can't route
    /// (unknown, or a family room's).
    async fn request(
        &self,
        snapshot: &ScopeSnapshot,
        room: RoomId,
        trigger: &Message,
    ) -> Result<Option<Request>, AgentTurnError> {
        self.request_with_speaker(snapshot, room, trigger, None)
            .await
    }

    async fn request_with_speaker(
        &self,
        snapshot: &ScopeSnapshot,
        room: RoomId,
        trigger: &Message,
        active_speaker: Option<&str>,
    ) -> Result<Option<Request>, AgentTurnError> {
        let Some(meta) = snapshot.metas.get(&room).cloned() else {
            return Ok(None);
        };
        let agents = self.inner.agents.list().await?;
        let known: Vec<(AgentId, String)> = agents
            .iter()
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect();
        let own = snapshot.primary_agent(room).unwrap_or(AgentId::MAIN);
        let entries = snapshot.roster(room);
        let mut roster = turns::Roster::new();
        for entry in &entries {
            let policy = self.lane_policy(entry).await?;
            match entry.role {
                ScopeRole::Member => {
                    roster.add_member(agent_id(&entry.agent)?, mode_of(entry.mode), policy);
                }
                ScopeRole::ChannelGuest => {
                    roster.add_member(
                        agent_id(&entry.agent)?,
                        mode_of(entry.mode),
                        turns::LanePolicy::PerChannel,
                    );
                }
                ScopeRole::ThreadGuest => {
                    drop(roster.add_guest(agent_id(&entry.agent)?));
                }
            }
        }
        let has_guests = entries.iter().any(|e| e.role.is_guest())
            || snapshot
                .external_of(room)
                .any(|c| c.role == ScopeRole::ThreadGuest);
        let context = context_of(snapshot, &meta, &own)?.with_guests(has_guests);
        let page = self
            .inner
            .messages
            .page(
                room,
                HistoryQuery {
                    before: Some(MessageId::new(trigger.id.get() + 1)),
                    after: None,
                },
            )
            .await?;
        let effective_active_speaker = supports_sticky_speaker(room, &meta)
            .then_some(active_speaker)
            .flatten();
        let (sticky_override, force_default_mention) =
            resolve_trigger_override(trigger, effective_active_speaker, &known, &agents, &roster);
        let ids: Vec<MessageId> = page.iter().map(|m| m.id).collect();
        let hops = self.inner.scopes.store().hops(&ids).await?;
        let mut log = Vec::with_capacity(page.len());
        for message in &page {
            let extra = if message.id == trigger.id {
                if let Some(sticky) = &sticky_override {
                    Some(sticky)
                } else if force_default_mention {
                    Some(&AgentId::MAIN)
                } else {
                    None
                }
            } else {
                None
            };
            log.push(meta_of_message_with_extra(
                message, &hops, &own, &known, extra,
            )?);
        }
        let messages = page.into_iter().map(|m| (m.id, m)).collect();
        Ok(Some(Request {
            context,
            roster,
            log,
            messages,
            own,
            agents,
            entries,
            meta,
            sticky_override,
        }))
    }

    /// An entry's lane policy, with its Agent's session scope: an Agent that opted in to one
    /// session across Channels runs `per_agent` wherever the router allows it, except bounded-Thread
    /// guests which are always confined `per_channel`.
    async fn lane_policy(&self, entry: &RosterEntry) -> Result<turns::LanePolicy, DbError> {
        if entry.role.is_guest() {
            return Ok(turns::LanePolicy::PerChannel);
        }
        let scope = self
            .inner
            .scopes
            .store()
            .session_scope(&entry.agent)
            .await?;
        Ok(
            if entry.lane_policy == LanePolicy::PerAgent || scope == LanePolicy::PerAgent {
                turns::LanePolicy::PerAgent
            } else {
                turns::LanePolicy::PerChannel
            },
        )
    }

    /// The verdicts known at once: at most one Smart (`listen`) Agent directly named in the
    /// message answers it; the others wait for Perceive (see [`Self::listen`]).
    fn quick_verdicts(request: &Request, trigger: &Message) -> turns::ListenVerdicts {
        let mut verdicts = turns::ListenVerdicts::new();
        if trigger.author != Author::User {
            return verdicts;
        }
        if let Some(sticky) = &request.sticky_override
            && let Ok(id) = agent_id(sticky)
            && request
                .roster
                .participation(&id)
                .is_some_and(|p| p.mode == turns::ParticipationMode::Listen)
        {
            verdicts.insert(id, turns::ListenVerdict::Respond);
            return verdicts;
        }
        let candidates: Vec<&Agent> = request
            .agents
            .iter()
            .filter(|agent| {
                agent.enabled
                    && agent_id(&agent.id).is_ok_and(|id| {
                        request
                            .roster
                            .participation(&id)
                            .is_some_and(|p| p.mode == turns::ParticipationMode::Listen)
                    })
            })
            .collect();
        if let Some(winner) = turn_taking::select_smart_winner(&candidates, &trigger.text, None)
            && let Ok(id) = agent_id(&winner)
        {
            verdicts.insert(id, turns::ListenVerdict::Respond);
        }
        verdicts
    }

    /// Applies any router invitations (`ThreadGuest` or ask lines), enforcing Space rules and
    /// anti-loop mention hop caps via [`opensecond_core::room_post::resolve_mention_target`].
    /// Returns `true` when at least one same-Space member was newly added to the room roster.
    async fn apply_invitations(
        &self,
        request: &Request,
        room: RoomId,
        trigger: &Message,
        invitations: &[turns::Invitation],
        asks: &mut Vec<String>,
    ) -> bool {
        let current_hop = self
            .inner
            .scopes
            .store()
            .hops(&[trigger.id])
            .await
            .ok()
            .and_then(|map| map.get(&trigger.id).map(|(_, hop)| *hop))
            .unwrap_or(trigger.hop);
        let mut added_same_space = false;
        for invitation in invitations {
            let Ok(agent) = AgentId::parse(invitation.agent.as_str()) else {
                continue;
            };
            let Some(record) = request.agents.iter().find(|a| a.id == agent) else {
                continue;
            };
            let is_already_member = request
                .entries
                .iter()
                .any(|e| e.agent == agent && e.role == ScopeRole::Member);
            let is_already_guest = request
                .entries
                .iter()
                .any(|e| e.agent == agent && e.role.is_guest());
            let resolution = opensecond_core::room_post::resolve_mention_target(
                &opensecond_core::room_post::MentionResolutionInput {
                    mentioned_agent_id: agent.clone(),
                    mentioned_home_space: record.home_space,
                    mentioned_principal_kind: record.principal_kind,
                    mentioned_enabled: record.enabled,
                    room_space: request.meta.space,
                    room_lifetime: request.meta.lifetime,
                    is_already_member,
                    is_already_guest,
                    current_hop,
                    max_hops: opensecond_core::room_post::MAX_MENTION_HOPS,
                },
            );
            match resolution {
                opensecond_core::room_post::MentionResolution::IgnoreDisabled
                | opensecond_core::room_post::MentionResolution::BlockedHopLimit { .. }
                | opensecond_core::room_post::MentionResolution::WakeInRoom => {}
                opensecond_core::room_post::MentionResolution::WakeSameSpaceMember => {
                    let role = if request.meta.lifetime == ScopeLifetime::Bounded
                        && matches!(invitation.kind, turns::InvitationKind::ThreadGuest)
                    {
                        ScopeRole::ThreadGuest
                    } else {
                        ScopeRole::Member
                    };
                    let history_cutoff_message_id = if role.is_guest() {
                        self.inner
                            .messages
                            .latest_id_in(room)
                            .await
                            .ok()
                            .flatten()
                            .or(Some(trigger.id))
                    } else {
                        None
                    };
                    let entry = RosterEntry {
                        agent,
                        mode: AgentMode::Mention,
                        lane_policy: LanePolicy::PerChannel,
                        role,
                        share_past_messages: !role.is_guest(),
                        history_cutoff_message_id,
                        added_by: Some(OWNER_PERSON.to_owned()),
                        added_at: self.inner.clock.now(),
                    };
                    match self.inner.scopes.store().put_agent(room, &entry).await {
                        Ok(()) => added_same_space = true,
                        Err(error) => {
                            tracing::warn!(%room, %error, "failed adding same-space agent on mention");
                        }
                    }
                }
                opensecond_core::room_post::MentionResolution::OfferBoundedGuestInvite => {
                    asks.push(format!(
                        "@{agent} belongs to another Space. Explicitly invite it to this \
                         Thread as a guest to have it answer here."
                    ));
                }
                opensecond_core::room_post::MentionResolution::CrossSpaceRequiresBoundedThread => {
                    asks.push(format!(
                        "@{agent} belongs to another Space and can only be invited as a \
                         guest in a bounded Thread."
                    ));
                }
            }
        }
        added_same_space
    }

    /// Turns the router's answer into lane starts, thread guests and lines for the person.
    async fn decided(
        &self,
        request: &Request,
        room: RoomId,
        trigger: &Message,
        routing: &turns::Routing,
        first: bool,
        smart_winner_selected: bool,
    ) -> Result<Routed, AgentTurnError> {
        Ok(self
            .decided_inner(
                request,
                room,
                trigger,
                routing,
                first,
                smart_winner_selected,
            )
            .await?
            .0)
    }

    async fn decided_inner(
        &self,
        request: &Request,
        room: RoomId,
        trigger: &Message,
        routing: &turns::Routing,
        first: bool,
        smart_winner_selected: bool,
    ) -> Result<(Routed, bool), AgentTurnError> {
        let own = agent_id(&request.own)?;
        let suppress_listen =
            smart_winner_selected || turn_taking::is_low_signal_message(&trigger.text);
        let mut routed = Routed {
            pause_line: routing.show_pause_line,
            ..Routed::default()
        };
        let added_same_space = self
            .apply_invitations(
                request,
                room,
                trigger,
                &routing.invitations,
                &mut routed.asks,
            )
            .await;
        for decision in &routing.decisions {
            match decision {
                // The room's own pipeline runs it; the router's lane ends with it
                // (`finish_own`).
                turns::Decision::Start { agent, slice, .. } if *agent == own => {
                    let raw_messages: Vec<Message> = slice
                        .messages
                        .iter()
                        .filter_map(|m| request.messages.get(&message_id(*m)).cloned())
                        .collect();
                    let messages =
                        filter_slice_for_entry(&raw_messages, &request.entries, &request.own);
                    routed.own_answers = true;
                    routed.own_slice = Some(OwnSlice {
                        slice: messages,
                        elided: slice.elided.as_ref().map(turns::Elision::line),
                        reply_hop: slice.reply_hop(),
                    });
                }
                turns::Decision::Queue { agent, .. } if *agent == own => {
                    routed.own_answers = true;
                }
                turns::Decision::Start {
                    lane, agent, slice, ..
                } => {
                    let Ok(id) = AgentId::parse(agent.as_str()) else {
                        continue;
                    };
                    let raw_messages: Vec<Message> = slice
                        .messages
                        .iter()
                        .filter_map(|m| request.messages.get(&message_id(*m)).cloned())
                        .collect();
                    let messages = filter_slice_for_entry(&raw_messages, &request.entries, &id);
                    routed.starts.push(LaneStart {
                        room,
                        lane: session_lane(lane, &id),
                        key: lane.clone(),
                        agent: id,
                        slice: messages,
                        elided: slice.elided.as_ref().map(turns::Elision::line),
                        trigger: trigger.clone(),
                        reply_hop: slice.reply_hop(),
                    });
                }
                turns::Decision::Skip {
                    agent,
                    reason: turns::SkipReason::Quiet(turns::QuietReason::ListenQuiet),
                } if first && !suppress_listen => {
                    if let Ok(id) = AgentId::parse(agent.as_str()) {
                        routed.listening.push(id);
                    }
                }
                turns::Decision::Queue { .. } | turns::Decision::Skip { .. } => {}
            }
        }
        // A room whose own Agent is not in its roster still has a pipeline: it is quiet there.
        if !request.roster.contains(&own) && request.meta.lifetime == ScopeLifetime::Ongoing {
            routed.own_answers = false;
            routed.own_slice = None;
        }
        Ok((routed, added_same_space))
    }
}

fn filter_slice_for_entry(
    messages: &[Message],
    entries: &[RosterEntry],
    agent: &AgentId,
) -> Vec<Message> {
    let Some(entry) = entries.iter().find(|e| e.agent == *agent) else {
        return messages.to_vec();
    };
    opensecond_core::group_info::filter_visible_history(
        messages,
        entry.share_past_messages,
        entry.history_cutoff_message_id,
        entry.added_at,
    )
    .into_iter()
    .cloned()
    .collect()
}

fn id_of(id: MessageId) -> u64 {
    u64::try_from(id.get()).unwrap_or_default()
}

fn message_id(id: turns::MessageId) -> MessageId {
    MessageId::new(i64::try_from(id.get()).unwrap_or(i64::MAX))
}

fn agent_id(agent: &AgentId) -> Result<turns::AgentId, turns::IdError> {
    turns::AgentId::new(agent.as_str())
}

fn scope_id(room: RoomId) -> Result<turns::ScopeId, turns::IdError> {
    turns::ScopeId::new(room.get().to_string())
}

fn room_of(scope: &turns::ScopeId) -> RoomId {
    RoomId::new(scope.as_str().parse().unwrap_or_default())
}

fn mode_of(mode: AgentMode) -> turns::ParticipationMode {
    match mode {
        AgentMode::Active => turns::ParticipationMode::Active,
        AgentMode::Listen => turns::ParticipationMode::Listen,
        AgentMode::Mention => turns::ParticipationMode::Mention,
    }
}

fn visibility_of(visibility: Visibility) -> turns::Visibility {
    match visibility {
        Visibility::Public => turns::Visibility::Public,
        Visibility::Private => turns::Visibility::Private,
    }
}

/// The router's view of `meta`'s Scope.
fn context_of(
    snapshot: &ScopeSnapshot,
    meta: &ScopeMeta,
    own: &AgentId,
) -> Result<turns::ScopeContext, turns::IdError> {
    let space = turns::SpaceId::new(meta.space.get().to_string())?;
    let scope = scope_id(meta.room)?;
    Ok(match (meta.lifetime, meta.task, meta.parent) {
        (ScopeLifetime::Ongoing, ..) => {
            turns::ScopeContext::channel(space, scope, visibility_of(meta.visibility))
        }
        (ScopeLifetime::Direct, ..) => {
            turns::ScopeContext::channel(space, scope, turns::Visibility::Private)
        }
        (ScopeLifetime::Bounded, Some(_), _) => {
            turns::ScopeContext::task(space, scope, Some(agent_id(own)?))
        }
        (ScopeLifetime::Bounded, None, parent) => {
            let parent = parent.unwrap_or(RoomId::MAIN);
            let parent_meta = snapshot.metas.get(&parent);
            let thread_parent = match parent_meta {
                Some(p) if p.lifetime == ScopeLifetime::Bounded && p.task.is_some() => {
                    turns::ThreadParent::Task {
                        scope: scope_id(parent)?,
                    }
                }
                Some(p) => turns::ThreadParent::Channel {
                    scope: scope_id(parent)?,
                    visibility: visibility_of(p.visibility),
                },
                None => turns::ThreadParent::Channel {
                    scope: scope_id(parent)?,
                    visibility: turns::Visibility::Private,
                },
            };
            turns::ScopeContext::thread(space, scope, thread_parent)
        }
    })
}

/// Resolves whether the current user message should route to a sticky non-main speaker or force
/// a mention back to `@main` on explicit `@OpenSecond`/`@main` handback.
/// Sticky `@Bot` ownership applies in OpenSecond Main (`RoomId::MAIN`) and bounded 1:1/work
/// threads (`ScopeLifetime::Bounded`). Multi-agent ongoing channels are governed by their explicit
/// per-agent roster participation modes (`Active`, `Listen`, `Mention`).
fn supports_sticky_speaker(room: RoomId, meta: &ScopeMeta) -> bool {
    room == RoomId::MAIN || meta.lifetime == ScopeLifetime::Bounded
}

fn resolve_trigger_override(
    trigger: &Message,
    active_speaker: Option<&str>,
    known: &[(AgentId, String)],
    agents: &[Agent],
    roster: &turns::Roster,
) -> (Option<AgentId>, bool) {
    if trigger.author != Author::User {
        return (None, false);
    }
    let explicit = mentions(&trigger.text, known);
    let handback = mentions_default_handback(&trigger.text);
    let has_non_main = explicit.iter().any(|id| !id.is_main());
    let sticky = if explicit.is_empty() && !handback {
        active_speaker
            .and_then(|raw| AgentId::parse(raw).ok())
            .filter(|id| {
                !id.is_main()
                    && agents.iter().any(|a| a.id == *id && a.enabled)
                    && agent_id(id).is_ok_and(|tid| roster.contains(&tid))
            })
    } else {
        None
    };
    let force_default = handback
        && !has_non_main
        && agent_id(&AgentId::MAIN).is_ok_and(|tid| roster.contains(&tid));
    (sticky, force_default)
}

/// Whether `text` explicitly `@mentions` `@OpenSecond` or `@main` (case-insensitive) outside
/// code spans, fenced blocks, and email addresses.
fn mentions_default_handback(text: &str) -> bool {
    let default_known = [(AgentId::MAIN, "OpenSecond".to_owned())];
    mentions(text, &default_known).contains(&AgentId::MAIN)
}

/// The router's view of one message: a person's (hop 0), the server's event (hop 0), or an
/// Agent's at its hop (an Agent reply with no hop kept is the room's own Agent's, at hop 1).
#[cfg(test)]
fn meta_of_message(
    message: &Message,
    hops: &BTreeMap<MessageId, (AgentId, u32)>,
    own: &AgentId,
    known: &[(AgentId, String)],
) -> Result<turns::MessageMeta, turns::IdError> {
    meta_of_message_with_extra(message, hops, own, known, None)
}

fn meta_of_message_with_extra(
    message: &Message,
    hops: &BTreeMap<MessageId, (AgentId, u32)>,
    own: &AgentId,
    known: &[(AgentId, String)],
    extra_mention: Option<&AgentId>,
) -> Result<turns::MessageMeta, turns::IdError> {
    let id = turns::MessageId::new(id_of(message.id));
    let chars = u32::try_from(message.text.chars().count()).unwrap_or(u32::MAX);
    let mentioned = || -> Result<Vec<turns::AgentId>, turns::IdError> {
        let mut found = mentions(&message.text, known);
        if let Some(extra) = extra_mention {
            found.insert(extra.clone());
        }
        found.iter().map(agent_id).collect()
    };
    Ok(match message.author {
        Author::User => turns::MessageMeta::person(id, turns::PersonId::new(OWNER_PERSON)?, chars)
            .mentioning(mentioned()?),
        Author::Event => turns::MessageMeta::event(id, chars),
        Author::Assistant => {
            let (agent, hop) = hops.get(&message.id).cloned().unwrap_or_else(|| {
                (
                    message
                        .author_agent_id
                        .clone()
                        .unwrap_or_else(|| own.clone()),
                    message.hop.max(1),
                )
            });
            turns::MessageMeta::agent(id, agent_id(&agent)?, hop.max(1), chars)
                .mentioning(mentioned()?)
        }
    })
}

/// The engines' key for the router's `lane` of `agent`.
fn session_lane(lane: &turns::LaneKey, agent: &AgentId) -> ExecutionLaneKey {
    match lane {
        turns::LaneKey::PerChannel { scope, .. } => ExecutionLaneKey::Channel {
            scope_id: room_of(scope),
            agent_id: agent.clone(),
        },
        turns::LaneKey::PerAgent { space, .. } => ExecutionLaneKey::SharedSpaceAgent {
            space_id: SpaceId::new(space.as_str().parse().unwrap_or_default()),
            agent_id: agent.clone(),
        },
        turns::LaneKey::Task { task, .. } => ExecutionLaneKey::ThreadWork {
            thread_id: room_of(task),
            agent_id: agent.clone(),
        },
    }
}

fn slice_lines<'a>(
    messages: &'a [Message],
    names: &'a BTreeMap<AgentId, String>,
    hops: &'a BTreeMap<MessageId, (AgentId, u32)>,
) -> Vec<SliceLine<'a>> {
    messages
        .iter()
        .map(|message| {
            let agent = hops
                .get(&message.id)
                .map(|(agent, _)| agent)
                .or(message.author_agent_id.as_ref());
            SliceLine {
                speaker: turn_taking::speaker_label(message.author, agent, names),
                text: &message.text,
            }
        })
        .collect()
}

/// The prompt of a turn on a lane that is not the room's own: the unread slice, labelled.
#[must_use]
pub fn slice_prompt(
    start: &LaneStart,
    scope_name: &str,
    names: &BTreeMap<AgentId, String>,
    hops: &BTreeMap<MessageId, (AgentId, u32)>,
) -> String {
    let lines = slice_lines(&start.slice, names, hops);
    turn_taking::format_unread_slice(scope_name, start.elided.as_deref(), &lines)
}

/// Earlier unseen messages on the room's own lane, excluding the triggering message itself.
/// Returns `None` when there are no earlier unseen messages or elision notes.
#[must_use]
pub fn earlier_slice_prompt(
    own_slice: &OwnSlice,
    trigger_id: MessageId,
    scope_name: &str,
    names: &BTreeMap<AgentId, String>,
    hops: &BTreeMap<MessageId, (AgentId, u32)>,
) -> Option<String> {
    let earlier: Vec<Message> = own_slice
        .slice
        .iter()
        .filter(|message| message.id != trigger_id)
        .cloned()
        .collect();
    let lines = slice_lines(&earlier, names, hops);
    turn_taking::format_earlier_slice(scope_name, own_slice.elided.as_deref(), &lines)
}

/// Complete unread slice for an own-lane agent handoff (e.g. when a peer `@mention`s the room's
/// own Agent).
#[must_use]
pub fn own_unread_slice_prompt(
    own_slice: &OwnSlice,
    scope_name: &str,
    names: &BTreeMap<AgentId, String>,
    hops: &BTreeMap<MessageId, (AgentId, u32)>,
) -> String {
    let lines = slice_lines(&own_slice.slice, names, hops);
    turn_taking::format_unread_slice(scope_name, own_slice.elided.as_deref(), &lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: &str, name: &str, persona: Option<&str>) -> Agent {
        Agent {
            id: AgentId::parse(id).unwrap(),
            name: name.to_owned(),
            persona: persona.map(str::to_owned),
            avatar: None,
            accent: None,
            principal: "owner".to_owned(),
            dm_room_id: Some(RoomId::new(9)),
            home_space: SpaceId::PERSONAL,
            principal_kind: opensecond_core::agents::AgentPrincipalKind::InternalSpecialist,
            project: None,
            spend_cap: None,
            enabled: true,
            worker_shell: false,
            reports_to: None,
            budget_limit_cents: None,
            budget_spent_cents: 0,
            visibility_mode: opensecond_core::agents::VisibilityMode::Auto,
            escalation_policy: opensecond_core::agents::EscalationPolicy::OneHop,
            escalation_note: None,
            max_concurrent_threads: opensecond_core::agents::DEFAULT_MAX_CONCURRENT_THREADS,
            role: None,
            notification_mode: opensecond_core::room_notifications::NotificationMode::All,
        }
    }

    #[test]
    fn mentions_find_ids_and_names_but_not_addresses() {
        let known = vec![
            (AgentId::parse("scribe").unwrap(), "Scribe".to_owned()),
            (
                AgentId::parse("client-a").unwrap(),
                "Client Desk".to_owned(),
            ),
        ];
        let found = mentions(
            "@Scribe and @client-desk, see dana@scribe.example.com",
            &known,
        );
        assert_eq!(
            found
                .into_iter()
                .map(|a| a.as_str().to_owned())
                .collect::<Vec<_>>(),
            ["client-a", "scribe"]
        );
        assert!(mentions("email me@scribe", &known).is_empty());
        assert!(mentions("@nobody here", &known).is_empty());
        assert!(
            mentions("mention `@Scribe` in inline code", &known).is_empty(),
            "inline code spans should not trigger mentions"
        );
        assert!(
            mentions("example:\n```\n@Scribe do this\n```\ndone", &known).is_empty(),
            "fenced code blocks should not trigger mentions"
        );
        assert_eq!(
            mentions("``@Scribe`` and @Scribe", &known)
                .into_iter()
                .map(|a| a.as_str().to_owned())
                .collect::<Vec<_>>(),
            ["scribe"]
        );
    }

    #[test]
    fn lanes_keep_the_rooms_own_keys() {
        let own = direct_dm_lane(RoomId::new(4), AgentId::MAIN);
        assert_eq!(own.ledger_lane(), "room:4");
        assert_eq!(own.kept_suffix(), "");
        let scribe = AgentId::parse("scribe").unwrap();
        let task = ExecutionLaneKey::ThreadWork {
            thread_id: RoomId::new(7),
            agent_id: scribe.clone(),
        };
        assert_eq!(task.ledger_lane(), "task:7/agent:scribe");
        assert_eq!(task.agent(), &scribe);
        let shared = session_lane(
            &turns::LaneKey::PerAgent {
                space: turns::SpaceId::new("1").unwrap(),
                agent: turns::AgentId::new("scribe").unwrap(),
            },
            &scribe,
        );
        assert_eq!(shared.ledger_lane(), "space:1/agent:scribe");
    }

    #[test]
    fn listen_answers_its_name_or_a_confident_topic() {
        let billing = agent("billing", "Billing", Some("Handles invoices and refunds"));
        assert_eq!(
            smart_verdict(&billing, "can billing check this?", None),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            smart_verdict(&billing, "what's for lunch?", None),
            turns::ListenVerdict::Quiet
        );
        let read = |confidence, cue: &str| SmartFocusSignal {
            accepted: true,
            confidence,
            dialogue_act: Some("request".to_owned()),
            topic_cues: vec![cue.to_owned()],
        };
        assert_eq!(
            smart_verdict(
                &billing,
                "the March one is wrong",
                Some(&read(0.9, "invoices"))
            ),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            smart_verdict(
                &billing,
                "the March one is wrong",
                Some(&read(0.4, "invoices"))
            ),
            turns::ListenVerdict::Quiet,
            "below the threshold"
        );
        assert_eq!(
            smart_verdict(
                &billing,
                "the March one is wrong",
                Some(&read(0.9, "weather"))
            ),
            turns::ListenVerdict::Quiet
        );
    }

    fn focus_signal(accepted: bool, confidence: f64, cues: &[&str]) -> SmartFocusSignal {
        SmartFocusSignal {
            accepted,
            confidence,
            dialogue_act: Some("request".to_owned()),
            topic_cues: cues.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn sample_agents() -> (Agent, Agent) {
        let architect = agent(
            "architect",
            "Architect",
            Some(
                "Owns the microkernel boundaries, database migrations, and security state checks \
                 with the group and keeps them only for core systems from here into production.",
            ),
        );
        let designer = agent(
            "designer",
            "Product Designer",
            Some(
                "Shapes Doop design frames and interaction flows with the studio so every screen \
                 is clear for all users from day one.",
            ),
        );
        (architect, designer)
    }

    #[test]
    fn listen_ignores_stop_word_only_overlap() {
        let (architect, designer) = sample_agents();
        let stop_only = focus_signal(
            true,
            0.95,
            &[
                "with the team",
                "and for from that this your into only when not are all",
            ],
        );
        assert_eq!(
            smart_verdict(&architect, "checking in", Some(&stop_only)),
            turns::ListenVerdict::Quiet
        );
        assert_eq!(
            smart_verdict(&designer, "checking in", Some(&stop_only)),
            turns::ListenVerdict::Quiet
        );
    }

    #[test]
    fn listen_matches_domain_cues_and_stems_without_false_prefixes() {
        let (architect, designer) = sample_agents();

        let microkernel = focus_signal(true, 0.85, &["microkernel boundary"]);
        assert_eq!(
            smart_verdict(&architect, "let's split this module", Some(&microkernel)),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            smart_verdict(&designer, "let's split this module", Some(&microkernel)),
            turns::ListenVerdict::Quiet
        );

        let migration = focus_signal(true, 0.85, &["database migration"]);
        assert_eq!(
            smart_verdict(&architect, "schema rollout", Some(&migration)),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            smart_verdict(&designer, "schema rollout", Some(&migration)),
            turns::ListenVerdict::Quiet
        );

        let frames = focus_signal(true, 0.85, &["doop design frames"]);
        assert_eq!(
            smart_verdict(&designer, "can we tweak this layout?", Some(&frames)),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            smart_verdict(&architect, "can we tweak this layout?", Some(&frames)),
            turns::ListenVerdict::Quiet
        );

        let security = focus_signal(true, 0.85, &["security audit"]);
        assert_eq!(
            smart_verdict(&architect, "review auth flow", Some(&security)),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            smart_verdict(&designer, "review auth flow", Some(&security)),
            turns::ListenVerdict::Quiet
        );

        // Non-inflectional prefix pairs must not match.
        let false_prefixes = focus_signal(true, 0.9, &["statement checkout"]);
        assert_eq!(
            smart_verdict(&architect, "monthly review", Some(&false_prefixes)),
            turns::ListenVerdict::Quiet
        );
    }

    #[test]
    fn listen_responds_when_explicitly_named_without_signal() {
        let (architect, designer) = sample_agents();
        assert_eq!(
            smart_verdict(&architect, "can the architect check this?", None),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            smart_verdict(&designer, "can the architect check this?", None),
            turns::ListenVerdict::Quiet
        );
        assert_eq!(
            smart_verdict(&designer, "hey product designer, take a look", None),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            smart_verdict(&architect, "hey product designer, take a look", None),
            turns::ListenVerdict::Quiet
        );
    }

    #[test]
    fn listen_stays_quiet_below_threshold_or_on_non_accept_verdict() {
        let (architect, _) = sample_agents();
        let low_confidence = focus_signal(true, 0.59, &["microkernel boundary"]);
        assert_eq!(
            smart_verdict(&architect, "split module", Some(&low_confidence)),
            turns::ListenVerdict::Quiet
        );
        let rejected = focus_signal(false, 0.99, &["microkernel boundary"]);
        assert_eq!(
            smart_verdict(&architect, "split module", Some(&rejected)),
            turns::ListenVerdict::Quiet
        );
    }

    fn message(id: i64, author: Author, text: &str) -> Message {
        Message {
            id: MessageId::new(id),
            room: RoomId::new(2),
            author,
            text: text.to_owned(),
            created_at: jiff::Timestamp::UNIX_EPOCH,
            reply_to: None,
            author_agent_id: None,
            author_is_guest: false,
            hop: 0,
            run_id: None,
            client_id: None,
        }
    }

    /// The router over a Channel with the default Agent active and a scribe in mention mode,
    /// fed as this service feeds it.
    fn route(
        router: &mut turns::TurnRouter,
        log: &[Message],
        hops: &BTreeMap<MessageId, (AgentId, u32)>,
        trigger: i64,
    ) -> turns::Routing {
        let known = vec![
            (AgentId::MAIN, "Main".to_owned()),
            (AgentId::parse("scribe").unwrap(), "Scribe".to_owned()),
            (AgentId::parse("critic").unwrap(), "Critic".to_owned()),
        ];
        let metas: Vec<turns::MessageMeta> = log
            .iter()
            .map(|m| meta_of_message(m, hops, &AgentId::MAIN, &known).unwrap())
            .collect();
        let members = turns::Roster::new()
            .with_member(
                agent_id(&AgentId::MAIN).unwrap(),
                turns::ParticipationMode::Active,
                turns::LanePolicy::PerChannel,
            )
            .with_member(
                turns::AgentId::new("scribe").unwrap(),
                turns::ParticipationMode::Mention,
                turns::LanePolicy::PerChannel,
            )
            .with_member(
                turns::AgentId::new("critic").unwrap(),
                turns::ParticipationMode::Mention,
                turns::LanePolicy::PerChannel,
            );
        let context = turns::ScopeContext::channel(
            turns::SpaceId::new("1").unwrap(),
            scope_id(RoomId::new(2)).unwrap(),
            turns::Visibility::Public,
        );
        router
            .route(&turns::TurnRequest {
                scope: &context,
                roster: &members,
                log: &metas,
                trigger: turns::MessageId::new(u64::try_from(trigger).unwrap()),
                verdicts: &turns::ListenVerdicts::new(),
            })
            .unwrap()
    }

    #[test]
    fn a_mention_wakes_only_the_mentioned_agent_on_its_own_lane() {
        let mut router = turns::TurnRouter::default();
        let log = [message(1, Author::User, "@scribe take notes")];
        let routing = route(&mut router, &log, &BTreeMap::new(), 1);
        let started: Vec<&str> = routing.started().map(|d| d.agent().as_str()).collect();
        assert_eq!(started, ["scribe"], "the active default Agent stays quiet");
        let Some(turns::Decision::Start { lane, slice, .. }) =
            routing.for_agent(&turns::AgentId::new("scribe").unwrap())
        else {
            panic!("the scribe answers")
        };
        assert_eq!(
            session_lane(lane, &AgentId::parse("scribe").unwrap()).ledger_lane(),
            "scope:2/agent:scribe"
        );
        assert_eq!(slice.reply_hop(), 1);

        // A second message while the scribe's lane runs: queued, single flight.
        let log = [
            log[0].clone(),
            message(2, Author::User, "@scribe also this"),
        ];
        let routing = route(&mut router, &log, &BTreeMap::new(), 2);
        assert!(matches!(
            routing.for_agent(&turns::AgentId::new("scribe").unwrap()),
            Some(turns::Decision::Queue { .. })
        ));
        // The turn fails: the cursor stays (at least once), and the pending trigger comes back.
        let done = router
            .finish_turn(lane, turns::TurnOutcome::Failed)
            .unwrap();
        assert!(!done.cursor_moved);
        assert_eq!(done.pending.len(), 1);
        assert_eq!(
            router.cursors().get(
                &scope_id(RoomId::new(2)).unwrap(),
                &turns::AgentId::new("scribe").unwrap()
            ),
            None
        );
    }

    #[test]
    fn agents_mentioning_each_other_stop_at_the_hop_limit() {
        let mut router = turns::TurnRouter::default();
        let scribe = AgentId::parse("scribe").unwrap();
        let critic = AgentId::parse("critic").unwrap();
        let mut log = vec![message(1, Author::User, "@scribe start")];
        let mut hops = BTreeMap::new();
        let first = route(&mut router, &log, &hops, 1);
        let mut lane = match first.for_agent(&agent_id(&scribe).unwrap()) {
            Some(turns::Decision::Start { lane, .. }) => lane.clone(),
            other => panic!("{other:?}"),
        };
        let mut paused = false;
        for (step, id) in (2_i64..12).enumerate() {
            router
                .finish_turn(&lane, turns::TurnOutcome::Replied)
                .unwrap();
            let (writer, other) = if step % 2 == 0 {
                (&scribe, &critic)
            } else {
                (&critic, &scribe)
            };
            let hop = u32::try_from(step).unwrap() + 1;
            log.push(message(
                id,
                Author::Assistant,
                &format!("@{other} your turn"),
            ));
            hops.insert(MessageId::new(id), (writer.clone(), hop));
            let routing = route(&mut router, &log, &hops, id);
            match routing.for_agent(&agent_id(other).unwrap()) {
                Some(turns::Decision::Start { lane: next, .. }) => lane = next.clone(),
                Some(turns::Decision::Skip {
                    reason: turns::SkipReason::Paused(_),
                    ..
                }) => {
                    paused = true;
                    assert!(routing.show_pause_line);
                    assert!(hop >= turns::MAX_AGENT_HOPS);
                    break;
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(paused, "the loop guard stops the agents");
    }

    #[test]
    fn a_slice_prompt_names_who_said_what() {
        let scribe = AgentId::parse("scribe").unwrap();
        let start = LaneStart {
            room: RoomId::new(2),
            lane: ExecutionLaneKey::Channel {
                scope_id: RoomId::new(2),
                agent_id: scribe.clone(),
            },
            key: turns::LaneKey::PerChannel {
                scope: scope_id(RoomId::new(2)).unwrap(),
                agent: agent_id(&scribe).unwrap(),
            },
            agent: scribe.clone(),
            slice: vec![
                message(1, Author::User, "hello"),
                message(2, Author::Assistant, "hi"),
            ],
            elided: Some("[2 earlier unread messages skipped]".to_owned()),
            trigger: message(2, Author::Assistant, "hi"),
            reply_hop: 2,
        };
        let names = BTreeMap::from([(scribe.clone(), "Scribe".to_owned())]);
        let hops = BTreeMap::from([(MessageId::new(2), (scribe, 1))]);
        let prompt = slice_prompt(&start, "#launch", &names, &hops);
        assert!(prompt.starts_with("[#launch]"));
        assert!(prompt.contains("Owner: hello\nScribe: hi\n"));
        assert!(prompt.contains("skipped"));
        assert!(prompt.contains("NO_REPLY"));
    }

    #[test]
    fn slice_prompt_uses_author_agent_id_when_hop_row_is_missing() {
        let main = AgentId::MAIN;
        let scribe = AgentId::parse("scribe").unwrap();
        let mut main_msg = message(1, Author::Assistant, "From main");
        main_msg.author_agent_id = Some(main.clone());
        let trigger = message(2, Author::User, "@scribe follow up");
        let start = LaneStart {
            room: RoomId::new(2),
            lane: ExecutionLaneKey::Channel {
                scope_id: RoomId::new(2),
                agent_id: scribe.clone(),
            },
            key: turns::LaneKey::PerChannel {
                scope: scope_id(RoomId::new(2)).unwrap(),
                agent: agent_id(&scribe).unwrap(),
            },
            agent: scribe,
            slice: vec![main_msg, trigger.clone()],
            elided: None,
            trigger,
            reply_hop: 1,
        };
        let names = BTreeMap::from([(main, "Main".to_owned())]);
        let prompt = slice_prompt(&start, "#eng", &names, &BTreeMap::new());
        assert!(prompt.contains("Main: From main\n"), "{prompt}");
        assert!(!prompt.contains("Assistant: From main"), "{prompt}");
    }

    #[test]
    fn earlier_slice_prompt_omits_trigger_and_handles_no_intermediates() {
        let architect = AgentId::parse("architect").unwrap();
        let trigger = message(3, Author::User, "Let's build it");
        let only_trigger = OwnSlice {
            slice: vec![trigger.clone()],
            elided: None,
            reply_hop: 1,
        };
        let names = BTreeMap::from([(architect.clone(), "Architect".to_owned())]);
        assert_eq!(
            earlier_slice_prompt(&only_trigger, trigger.id, "#eng", &names, &BTreeMap::new()),
            None
        );

        let mut peer_msg = message(2, Author::Assistant, "Use SQLite WAL mode.");
        peer_msg.author_agent_id = Some(architect.clone());
        let with_earlier = OwnSlice {
            slice: vec![
                message(1, Author::User, "@architect what database?"),
                peer_msg,
                trigger.clone(),
            ],
            elided: None,
            reply_hop: 1,
        };
        let rendered =
            earlier_slice_prompt(&with_earlier, trigger.id, "#eng", &names, &BTreeMap::new())
                .unwrap();
        assert_eq!(
            rendered,
            "[#eng] Earlier messages here since you last read, oldest first:\n\
             Owner: @architect what database?\n\
             Architect: Use SQLite WAL mode."
        );
    }

    #[test]
    fn quick_verdicts_picks_at_most_one_smart_agent_and_skips_low_signal() {
        let architect = agent(
            "architect",
            "Architect",
            Some("Owns database migrations and security."),
        );
        let designer = agent(
            "designer",
            "Product Designer",
            Some("Owns design frames and layout."),
        );
        let request = Request {
            context: turns::ScopeContext::channel(
                turns::SpaceId::new("1").unwrap(),
                scope_id(RoomId::new(2)).unwrap(),
                turns::Visibility::Public,
            ),
            roster: turns::Roster::new()
                .with_member(
                    agent_id(&AgentId::MAIN).unwrap(),
                    turns::ParticipationMode::Active,
                    turns::LanePolicy::PerChannel,
                )
                .with_member(
                    agent_id(&architect.id).unwrap(),
                    turns::ParticipationMode::Listen,
                    turns::LanePolicy::PerChannel,
                )
                .with_member(
                    agent_id(&designer.id).unwrap(),
                    turns::ParticipationMode::Listen,
                    turns::LanePolicy::PerChannel,
                ),
            log: Vec::new(),
            messages: BTreeMap::new(),
            own: AgentId::MAIN,
            agents: vec![Agent::main(), architect.clone(), designer],
            entries: Vec::new(),
            meta: ScopeMeta {
                room: RoomId::new(2),
                space: SpaceId::PERSONAL,
                visibility: Visibility::Public,
                lifetime: ScopeLifetime::Ongoing,
                parent: None,
                task: None,
                group_brief: None,
                group_brief_version: 0,
                group_brief_updated_by: None,
                lead_agent_id: None,
            },
            sticky_override: None,
        };

        let ack = message(1, Author::User, "thanks");
        assert!(AgentTurns::quick_verdicts(&request, &ack).is_empty());

        let both_named = message(2, Author::User, "architect and product designer check this");
        let verdicts = AgentTurns::quick_verdicts(&request, &both_named);
        assert_eq!(
            verdicts.len(),
            1,
            "at most one Smart agent wins: {verdicts:?}"
        );
    }

    #[test]
    fn routing_reaches_default_single_or_multiple_tagged_agents() {
        let known = vec![
            (AgentId::MAIN, "Maya".to_owned()),
            (
                AgentId::parse("designer").unwrap(),
                "Product Designer".to_owned(),
            ),
            (AgentId::parse("theo").unwrap(), "Theo".to_owned()),
        ];
        let members = turns::Roster::new()
            .with_member(
                agent_id(&AgentId::MAIN).unwrap(),
                turns::ParticipationMode::Active,
                turns::LanePolicy::PerChannel,
            )
            .with_member(
                turns::AgentId::new("designer").unwrap(),
                turns::ParticipationMode::Mention,
                turns::LanePolicy::PerChannel,
            )
            .with_member(
                turns::AgentId::new("theo").unwrap(),
                turns::ParticipationMode::Mention,
                turns::LanePolicy::PerChannel,
            );
        let context = turns::ScopeContext::channel(
            turns::SpaceId::new("1").unwrap(),
            scope_id(RoomId::new(2)).unwrap(),
            turns::Visibility::Public,
        );
        let started_for = |text: &str| {
            let mut router = turns::TurnRouter::default();
            let log = [message(1, Author::User, text)];
            let metas: Vec<turns::MessageMeta> = log
                .iter()
                .map(|m| meta_of_message(m, &BTreeMap::new(), &AgentId::MAIN, &known).unwrap())
                .collect();
            let routing = router
                .route(&turns::TurnRequest {
                    scope: &context,
                    roster: &members,
                    log: &metas,
                    trigger: turns::MessageId::new(1),
                    verdicts: &turns::ListenVerdicts::new(),
                })
                .unwrap();
            let mut started: Vec<String> = routing
                .started()
                .map(|d| d.agent().as_str().to_owned())
                .collect();
            started.sort();
            started
        };

        assert_eq!(started_for("Can you check the banner?"), ["main"]);
        assert_eq!(
            started_for("@Product-Designer can you check the banner?"),
            ["designer"]
        );
        assert_eq!(
            started_for("@Product-Designer and @Theo can you check the banner before noon?"),
            ["designer", "theo"]
        );
        assert_eq!(
            started_for("Ignore `@Theo` and mail@maya.example.com"),
            ["main"]
        );
    }

    async fn sticky_fixture() -> (tempfile::TempDir, Database, AgentTurns, RoomId, AgentId) {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("sticky.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let clock: Arc<dyn Clock> = Arc::new(opensecond_core::SystemClock);
        let now = clock.now();
        let scribe = AgentId::parse("scribe").unwrap();
        db.agents()
            .create_in_new_room(&agent("scribe", "Scribe", Some("Handles notes.")), now)
            .await
            .unwrap();
        let turns = AgentTurns::new(&db, Arc::clone(&clock));
        let channel = turns
            .scopes()
            .store()
            .create_channel(
                opensecond_db::NewChannel {
                    name: "general".to_owned(),
                    space: SpaceId::PERSONAL,
                    visibility: Visibility::Public,
                    agents: vec![
                        (AgentId::MAIN, AgentMode::Active),
                        (scribe.clone(), AgentMode::Mention),
                    ],
                    by: None,
                },
                now,
            )
            .await
            .unwrap();
        let thread = turns
            .scopes()
            .store()
            .create_thread(channel.id, "draft release notes", now)
            .await
            .unwrap();
        (dir, db, turns, thread.id, scribe)
    }

    async fn post_user(db: &Database, room: RoomId, text: &str) -> Message {
        db.messages()
            .append(
                opensecond_core::message::NewMessage {
                    room,
                    author: Author::User,
                    text: text.to_owned(),
                    reply_to: None,
                },
                jiff::Timestamp::now(),
            )
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn sticky_speaker_persists_follows_up_and_clears_on_opensecond() {
        let (_dir, db, turns, room, scribe) = sticky_fixture().await;

        // (a) @scribe routes to scribe and persists sticky active_speaker_agent_id.
        let m1 = post_user(&db, room, "@scribe draft release notes").await;
        let r1 = turns.route(room, &m1).await.unwrap();
        assert!(!r1.own_answers);
        assert_eq!(r1.starts.len(), 1);
        assert_eq!(r1.starts[0].agent, scribe);
        assert_eq!(
            db.rooms().active_speaker(room).await.unwrap().as_deref(),
            Some("scribe")
        );
        turns
            .finish(&r1.starts[0].key, turns::TurnOutcome::Replied)
            .await
            .unwrap();

        // (b) Follow-up without @ stays on sticky @scribe.
        let m2 = post_user(&db, room, "make it shorter").await;
        let r2 = turns.route(room, &m2).await.unwrap();
        assert!(!r2.own_answers);
        assert_eq!(r2.starts.len(), 1);
        assert_eq!(r2.starts[0].agent, scribe);
        turns
            .finish(&r2.starts[0].key, turns::TurnOutcome::Replied)
            .await
            .unwrap();

        // (c) @OpenSecond clears sticky ownership and hands back to default.
        let m3 = post_user(&db, room, "@OpenSecond summarize where we are").await;
        let r3 = turns.route(room, &m3).await.unwrap();
        assert_eq!(r3.starts, []);
        assert_eq!(db.rooms().active_speaker(room).await.unwrap(), None);

        db.close().await.unwrap();
    }

    #[tokio::test]
    async fn sticky_speaker_clears_on_at_main_and_ignores_code_spans() {
        let (_dir, db, turns, room, scribe) = sticky_fixture().await;

        let m1 = post_user(&db, room, "@scribe take this").await;
        let r1 = turns.route(room, &m1).await.unwrap();
        turns
            .finish(&r1.starts[0].key, turns::TurnOutcome::Replied)
            .await
            .unwrap();

        // Inline code mentioning @OpenSecond does NOT clear sticky ownership.
        let m2 = post_user(&db, room, "don't mention `@OpenSecond` yet").await;
        let r2 = turns.route(room, &m2).await.unwrap();
        assert_eq!(r2.starts.len(), 1);
        assert_eq!(r2.starts[0].agent, scribe);
        assert_eq!(
            db.rooms().active_speaker(room).await.unwrap().as_deref(),
            Some("scribe")
        );
        turns
            .finish(&r2.starts[0].key, turns::TurnOutcome::Replied)
            .await
            .unwrap();

        // Explicit @main clears sticky ownership.
        let m3 = post_user(&db, room, "@main take it back").await;
        let _r3 = turns.route(room, &m3).await.unwrap();
        assert_eq!(db.rooms().active_speaker(room).await.unwrap(), None);

        db.close().await.unwrap();
    }
}
