//! Multi-agent turns over `opensecond-agent-turn` (ADR 0045 Section 4): who answers a message in a
//! Scope, on which session lane, with which slice of unread messages, and when Agents must stop
//! answering each other.
//!
//! The router itself (`opensecond_agent_turn::TurnRouter`) is zero-I/O. This service feeds it what it
//! reads: the Scope ([`super::scopes`]), its effective roster (with each configured Agent's
//! session scope), the message log with who wrote what at which hop (`message_hops`) and whom
//! each message `@mention`s, and the `listen` verdicts. It keeps the read cursors in
//! `agent_cursors` (restored into the router on first use, so a restart loses nothing: a turn
//! cut off by it leaves its cursor where it was and the next slice repeats it), writes the thread
//! guests a person's mention lets in, and turns the router's lanes into [`SessionLane`]s, the
//! keys the engines' sessions are kept under.
//!
//! The room's own Agent keeps answering through the room's turn pipeline (`TalkService`): its
//! lane is [`opensecond_core::execution::ExecutionLaneKey::DirectDm`], whose session is the room's own (same kept-session key and
//! same prefix ledger lane as before Scopes had rosters). Every other Agent runs on its own lane.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use opensecond_agent_turn as turns;
use opensecond_core::agents::{Agent, AgentId, AgentPrincipalKind};
use opensecond_core::message::{Author, HistoryQuery, Message};
use opensecond_core::scope::{
    AgentMode, LanePolicy, RosterEntry, ScopeLifetime, ScopeMeta, ScopeRole, Visibility,
};
use opensecond_core::{Clock, MessageId, RoomId, SpaceId};
use opensecond_db::{AgentStore, Database, DbError, MessageStore};
use opensecond_plugin_perceive::{PerceiveFocusFeed, PerceiveFocusSignal, PerceiveFocusVerdict};

use super::scopes::{ScopeService, ScopeSnapshot};

/// The person every person's message is from, as the router names them.
const OWNER_PERSON: &str = "owner";

/// How long a `listen` Agent's relevance gate waits for Perceive's reading of a message.
const LISTEN_WAIT: Duration = Duration::from_secs(90);

/// The calibrated confidence Perceive's reading needs for a `listen` Agent to answer on it.
pub const LISTEN_THRESHOLD: f64 = 0.6;

use opensecond_core::execution::ExecutionLaneKey;

/// Compatibility alias preserving the module export while retiring the asymmetric `SessionLane::Own`
/// variant in favor of symmetric [`ExecutionLaneKey`].
pub type SessionLane = ExecutionLaneKey;

/// Helper constructing the DM lane key for `room` (preserving legacy `room:<id>` ledger key).
#[must_use]
pub const fn direct_dm_lane(room: RoomId, agent: AgentId) -> ExecutionLaneKey {
    ExecutionLaneKey::DirectDm {
        room_id: room,
        agent_id: agent,
    }
}

/// The Agents `text` `@mention`s, among `known` (each Agent with its name): `@id`, or `@name`
/// written with dashes for spaces, in any case. An `@` inside a word (an address), inline code
/// span (`` `...` ``), or fenced code block (`` ```...``` ``) is not a mention.
#[must_use]
pub fn mentions(text: &str, known: &[(AgentId, String)]) -> BTreeSet<AgentId> {
    let mut found = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut in_fence = false;
    let mut inline_ticks: Option<usize> = None;
    let mut line_start = true;
    let mut previous: Option<char> = None;

    while i < bytes.len() {
        if line_start && inline_ticks.is_none() && bytes[i..].starts_with(b"```") {
            let mut ticks = 0;
            while i + ticks < bytes.len() && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            in_fence = !in_fence;
            i += ticks;
            line_start = false;
            previous = Some('`');
            continue;
        }
        if !in_fence && bytes[i] == b'`' {
            let mut ticks = 0;
            while i + ticks < bytes.len() && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            match inline_ticks {
                Some(open) if ticks == open => inline_ticks = None,
                None => inline_ticks = Some(ticks),
                Some(_) => {}
            }
            i += ticks;
            line_start = false;
            previous = Some('`');
            continue;
        }
        let Some(c) = text[i..].chars().next() else {
            break;
        };
        let char_len = c.len_utf8();
        if !in_fence && inline_ticks.is_none() {
            let starts = c == '@' && previous.is_none_or(|p| !p.is_alphanumeric() && p != '.');
            if starts {
                let rest = &text[i + char_len..];
                let token: String = rest
                    .chars()
                    .take_while(|ch| ch.is_alphanumeric() || *ch == '-' || *ch == '_')
                    .collect();
                if !token.is_empty() {
                    let token = token.to_lowercase().replace('_', "-");
                    for (id, name) in known {
                        let slug = name.trim().to_lowercase().replace(' ', "-");
                        if id.as_str() == token || (!slug.is_empty() && slug == token) {
                            found.insert(id.clone());
                        }
                    }
                }
            }
        }
        line_start = c == '\n';
        previous = Some(c);
        i += char_len;
    }
    found
}

fn is_listen_stop_word(word: &str) -> bool {
    matches!(
        word,
        "about"
            | "all"
            | "also"
            | "and"
            | "any"
            | "are"
            | "been"
            | "being"
            | "but"
            | "can"
            | "could"
            | "did"
            | "does"
            | "done"
            | "each"
            | "every"
            | "for"
            | "from"
            | "had"
            | "has"
            | "have"
            | "her"
            | "here"
            | "him"
            | "his"
            | "how"
            | "into"
            | "its"
            | "just"
            | "keep"
            | "make"
            | "might"
            | "more"
            | "must"
            | "nor"
            | "not"
            | "only"
            | "onto"
            | "other"
            | "our"
            | "out"
            | "over"
            | "she"
            | "should"
            | "some"
            | "such"
            | "than"
            | "that"
            | "the"
            | "their"
            | "them"
            | "then"
            | "there"
            | "these"
            | "they"
            | "this"
            | "those"
            | "too"
            | "use"
            | "very"
            | "was"
            | "were"
            | "what"
            | "when"
            | "where"
            | "which"
            | "while"
            | "who"
            | "why"
            | "will"
            | "with"
            | "would"
            | "yet"
            | "you"
            | "your"
    )
}

fn listen_words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2)
        .map(str::to_lowercase)
        .filter(|w| !is_listen_stop_word(w))
        .collect()
}

fn listen_words_match(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.chars().count() < 4 {
        return false;
    }
    if let Some(rest) = long.strip_prefix(short) {
        return matches!(rest, "s" | "es" | "ed" | "er" | "ers" | "ing")
            || (short.ends_with('e') && rest == "d");
    }
    if let (Some(short_stem), Some(long_stem)) = (short.strip_suffix('y'), long.strip_suffix("ies"))
    {
        return short_stem.chars().count() >= 4 && short_stem == long_stem;
    }
    if let Some(stem) = short.strip_suffix('e')
        && stem.chars().count() >= 4
        && long
            .strip_prefix(stem)
            .is_some_and(|rest| matches!(rest, "ing" | "er" | "ers"))
    {
        return true;
    }
    false
}

/// The `listen` relevance gate for `agent` on a message with `text`: respond when the message
/// names the Agent, or when Perceive read it with confidence (accepted, at or over
/// [`LISTEN_THRESHOLD`]) and one of its topic cues matches a non-stop-word term in the Agent's
/// name or persona.
#[must_use]
pub fn listen_verdict(
    agent: &Agent,
    text: &str,
    signal: Option<&PerceiveFocusSignal>,
) -> turns::ListenVerdict {
    let said = listen_words(text);
    let name = listen_words(&agent.name);
    if !name.is_empty() && name.iter().all(|w| said.contains(w)) {
        return turns::ListenVerdict::Respond;
    }
    let Some(signal) = signal else {
        return turns::ListenVerdict::Quiet;
    };
    if signal.verdict != PerceiveFocusVerdict::Accept
        || signal.calibrated_confidence < LISTEN_THRESHOLD
    {
        return turns::ListenVerdict::Quiet;
    }
    let profile: BTreeSet<String> = name
        .into_iter()
        .chain(listen_words(agent.persona.as_deref().unwrap_or_default()))
        .collect();
    let relevant = signal
        .topic_cues
        .iter()
        .flat_map(|cue| listen_words(cue))
        .any(|cue| profile.iter().any(|word| listen_words_match(&cue, word)));
    if relevant {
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
    pub lane: SessionLane,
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

/// What routing one message decided.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Routed {
    /// Whether the room's own Agent answers it (on the room's own turn pipeline).
    pub own_answers: bool,
    /// Turns to start on other lanes.
    pub starts: Vec<LaneStart>,
    /// Lines for the person: an Agent mentioned outside the Channel, to add first.
    pub asks: Vec<String>,
    /// Whether to show [`turns::AGENTS_PAUSED_LINE`].
    pub pause_line: bool,
    /// `listen` Agents whose relevance is to be read when Perceive has read the message.
    pub listening: Vec<AgentId>,
}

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
    perceive: OnceLock<PerceiveFocusFeed>,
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
    meta: ScopeMeta,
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
                perceive: OnceLock::new(),
                clock,
            }),
        }
    }

    /// Reads `listen` verdicts from Perceive's feed (without taking signals off it).
    pub fn use_perceive(&self, feed: PerceiveFocusFeed) {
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
        let snapshot = self.inner.scopes.snapshot().await?;
        let Some(request) = self.request(&snapshot, room, trigger).await? else {
            return Ok(Routed::own_only());
        };
        let mut state = self.restored().await?;
        let verdicts = Self::quick_verdicts(&request, trigger);
        let routing = state.router.route(&turns::TurnRequest {
            scope: &request.context,
            roster: &request.roster,
            log: &request.log,
            trigger: turns::MessageId::new(id_of(trigger.id)),
            verdicts: &verdicts,
        })?;
        drop(state);
        self.decided(&request, room, trigger, &routing, true).await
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
                self.decided(&request, pending_room, &trigger, &routing, false)
                    .await?
                    .starts,
            );
        }
        Ok(starts)
    }

    /// Ends the room's own Agent's turn in `room` (run by the room's own pipeline) with
    /// `outcome`, keeping its cursor.
    ///
    /// # Errors
    ///
    /// [`AgentTurnError`].
    pub async fn finish_own(
        &self,
        room: RoomId,
        outcome: turns::TurnOutcome,
    ) -> Result<(), AgentTurnError> {
        let snapshot = self.inner.scopes.snapshot().await?;
        let own = agent_id(&snapshot.dm_agent(room).unwrap_or(AgentId::MAIN))?;
        let scope = scope_id(room)?;
        let lane = {
            let state = self.restored().await?;
            state
                .router
                .lanes()
                .busy()
                .find(|(_, turn)| turn.scope == scope && turn.agent == own)
                .map(|(lane, _)| lane.clone())
        };
        if let Some(lane) = lane {
            // The own lane's pending triggers are the room pipeline's to answer (it queued them).
            self.finish(&lane, outcome).await?;
        }
        Ok(())
    }

    /// Reads Perceive's verdict on `trigger` for `room`'s `listen` Agents in `agents` and
    /// routes the ones it says should respond. Returns the turns to start.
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
        if trigger.author != Author::User {
            return Ok(Vec::new());
        }
        let Some(feed) = self.inner.perceive.get() else {
            return Ok(Vec::new());
        };
        let signal = if let Some(existing) = feed.peek(trigger.id) {
            Some(existing)
        } else if feed.can_observe() {
            if let Err(err) = feed
                .observe_message(room, trigger.id, trigger.created_at)
                .await
            {
                tracing::debug!(%room, message = %trigger.id, %err, "immediate Perceive observation failed");
            }
            feed.observe(trigger.id, LISTEN_WAIT).await
        } else {
            None
        };
        let snapshot = self.inner.scopes.snapshot().await?;
        let Some(request) = self.request(&snapshot, room, trigger).await? else {
            return Ok(Vec::new());
        };
        let mut verdicts = turns::ListenVerdicts::new();
        for agent in &request.agents {
            if agents.contains(&agent.id)
                && listen_verdict(agent, &trigger.text, signal.as_ref())
                    == turns::ListenVerdict::Respond
            {
                verdicts.insert(agent_id(&agent.id)?, turns::ListenVerdict::Respond);
            }
        }
        let mut starts = Vec::new();
        for agent in verdicts.keys() {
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
                    agent,
                )?
            };
            starts.extend(
                self.decided(&request, room, trigger, &routing, false)
                    .await?
                    .starts,
            );
        }
        Ok(starts)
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
        let Some(meta) = snapshot.metas.get(&room).cloned() else {
            return Ok(None);
        };
        let agents = self.inner.agents.list().await?;
        let known: Vec<(AgentId, String)> = agents
            .iter()
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect();
        let own = snapshot.dm_agent(room).unwrap_or(AgentId::MAIN);
        let entries = snapshot.roster(room);
        let mut roster = turns::Roster::new();
        for entry in &entries {
            let policy = self.lane_policy(entry).await?;
            match entry.role {
                ScopeRole::Member => {
                    roster.add_member(agent_id(&entry.agent)?, mode_of(entry.mode), policy);
                }
                ScopeRole::ThreadGuest => {
                    drop(roster.add_guest(agent_id(&entry.agent)?));
                }
            }
        }
        let has_guests = entries.iter().any(|e| e.role == ScopeRole::ThreadGuest)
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
        let ids: Vec<MessageId> = page.iter().map(|m| m.id).collect();
        let hops = self.inner.scopes.store().hops(&ids).await?;
        let mut log = Vec::with_capacity(page.len());
        for message in &page {
            log.push(meta_of_message(message, &hops, &own, &known)?);
        }
        let messages = page.into_iter().map(|m| (m.id, m)).collect();
        Ok(Some(Request {
            context,
            roster,
            log,
            messages,
            own,
            agents,
            meta,
        }))
    }

    /// An entry's lane policy, with its Agent's session scope: an Agent that opted in to one
    /// session across Channels runs `per_agent` wherever the router allows it, except bounded-Thread
    /// guests which are always confined `per_channel`.
    async fn lane_policy(&self, entry: &RosterEntry) -> Result<turns::LanePolicy, DbError> {
        if entry.role == ScopeRole::ThreadGuest {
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

    /// The verdicts known at once: a `listen` Agent named in the message answers it; the
    /// others wait for Perceive (see [`Self::listen`]).
    fn quick_verdicts(request: &Request, trigger: &Message) -> turns::ListenVerdicts {
        let mut verdicts = turns::ListenVerdicts::new();
        for agent in &request.agents {
            let Ok(id) = agent_id(&agent.id) else {
                continue;
            };
            if request
                .roster
                .participation(&id)
                .is_some_and(|p| p.mode == turns::ParticipationMode::Listen)
                && listen_verdict(agent, &trigger.text, None) == turns::ListenVerdict::Respond
            {
                verdicts.insert(id, turns::ListenVerdict::Respond);
            }
        }
        verdicts
    }

    /// Applies any router invitations (`ThreadGuest` or ask lines), enforcing explicit bounded
    /// invitations for cross-Space and external-principal agents.
    async fn apply_invitations(
        &self,
        request: &Request,
        room: RoomId,
        invitations: &[turns::Invitation],
        asks: &mut Vec<String>,
    ) {
        for invitation in invitations {
            let Ok(agent) = AgentId::parse(invitation.agent.as_str()) else {
                continue;
            };
            let is_cross_space = request
                .agents
                .iter()
                .find(|a| a.id == agent)
                .is_some_and(|a| {
                    a.home_space != request.meta.space
                        || (a.principal_kind == AgentPrincipalKind::ExternalPrincipal
                            && request.meta.space == SpaceId::PERSONAL)
                });
            match invitation.kind {
                turns::InvitationKind::ThreadGuest if is_cross_space => {
                    asks.push(format!(
                        "@{agent} belongs to another Space. Explicitly invite it to this \
                         Thread as a guest to have it answer here."
                    ));
                }
                turns::InvitationKind::ThreadGuest => {
                    let entry = RosterEntry {
                        agent,
                        mode: AgentMode::Mention,
                        lane_policy: LanePolicy::PerChannel,
                        role: ScopeRole::ThreadGuest,
                        added_by: Some(OWNER_PERSON.to_owned()),
                        added_at: self.inner.clock.now(),
                    };
                    if let Err(error) = self.inner.scopes.store().put_agent(room, &entry).await {
                        tracing::warn!(%room, %error, "a thread guest wasn't let in");
                    }
                }
                turns::InvitationKind::AskToAddMember if is_cross_space => {
                    asks.push(format!(
                        "@{agent} belongs to another Space and can only be invited as a \
                         guest in a bounded Thread."
                    ));
                }
                turns::InvitationKind::AskToAddMember => asks.push(format!(
                    "@{agent} isn't in this Channel. Add it to the Channel to have it answer here."
                )),
                turns::InvitationKind::AskToAddGuest => asks.push(format!(
                    "@{agent} isn't in this conversation. Invite it to have it answer here."
                )),
            }
        }
    }

    /// Turns the router's answer into lane starts, thread guests and lines for the person.
    async fn decided(
        &self,
        request: &Request,
        room: RoomId,
        trigger: &Message,
        routing: &turns::Routing,
        first: bool,
    ) -> Result<Routed, AgentTurnError> {
        let own = agent_id(&request.own)?;
        let mut routed = Routed {
            pause_line: routing.show_pause_line,
            ..Routed::default()
        };
        self.apply_invitations(request, room, &routing.invitations, &mut routed.asks)
            .await;
        for decision in &routing.decisions {
            match decision {
                // The room's own pipeline runs it; the router's lane ends with it
                // (`finish_own`).
                turns::Decision::Start { agent, .. } if *agent == own => {
                    routed.own_answers = true;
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
                    let messages: Vec<Message> = slice
                        .messages
                        .iter()
                        .filter_map(|m| request.messages.get(&message_id(*m)).cloned())
                        .collect();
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
                } if first => {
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
        }
        Ok(routed)
    }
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

/// The router's view of one message: a person's (hop 0), the server's event (hop 0), or an
/// Agent's at its hop (an Agent reply with no hop kept is the room's own Agent's, at hop 1).
fn meta_of_message(
    message: &Message,
    hops: &BTreeMap<MessageId, (AgentId, u32)>,
    own: &AgentId,
    known: &[(AgentId, String)],
) -> Result<turns::MessageMeta, turns::IdError> {
    let id = turns::MessageId::new(id_of(message.id));
    let chars = u32::try_from(message.text.chars().count()).unwrap_or(u32::MAX);
    let mentioned = || -> Result<Vec<turns::AgentId>, turns::IdError> {
        mentions(&message.text, known)
            .iter()
            .map(agent_id)
            .collect()
    };
    Ok(match message.author {
        Author::User => turns::MessageMeta::person(id, turns::PersonId::new(OWNER_PERSON)?, chars)
            .mentioning(mentioned()?),
        Author::Event => turns::MessageMeta::event(id, chars),
        Author::Assistant => {
            let (agent, hop) = hops
                .get(&message.id)
                .cloned()
                .unwrap_or_else(|| (own.clone(), 1));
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

/// The prompt of a turn on a lane that is not the room's own: the unread slice, labelled.
#[must_use]
pub fn slice_prompt(
    start: &LaneStart,
    scope_name: &str,
    names: &BTreeMap<AgentId, String>,
    hops: &BTreeMap<MessageId, (AgentId, u32)>,
) -> String {
    let mut text = format!("[{scope_name}] The messages here since you last read, oldest first:\n");
    if let Some(elided) = &start.elided {
        text.push_str(elided);
        text.push('\n');
    }
    for message in &start.slice {
        let who = match message.author {
            Author::User => "Owner".to_owned(),
            Author::Event => "Event".to_owned(),
            Author::Assistant => hops
                .get(&message.id)
                .map(|(agent, _)| agent)
                .and_then(|agent| names.get(agent).cloned())
                .unwrap_or_else(|| "Assistant".to_owned()),
        };
        text.push_str(&who);
        text.push_str(": ");
        text.push_str(message.text.trim());
        text.push('\n');
    }
    text.push_str(
        "\nAnswer in this conversation if it needs you; otherwise answer NO_REPLY. \
         Mention another agent with @name only when you need its answer.",
    );
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: &str, name: &str, persona: Option<&str>) -> Agent {
        Agent {
            id: AgentId::parse(id).unwrap(),
            name: name.to_owned(),
            persona: persona.map(str::to_owned),
            principal: "owner".to_owned(),
            dm_room_id: Some(RoomId::new(9)),
            home_space: SpaceId::PERSONAL,
            principal_kind: AgentPrincipalKind::InternalSpecialist,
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
            listen_verdict(&billing, "can billing check this?", None),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            listen_verdict(&billing, "what's for lunch?", None),
            turns::ListenVerdict::Quiet
        );
        let read = |confidence, cue: &str| PerceiveFocusSignal {
            room: RoomId::new(2),
            message_id: MessageId::new(5),
            verdict: PerceiveFocusVerdict::Accept,
            dialogue_act: Some("request".to_owned()),
            topic_cues: vec![cue.to_owned()],
            step_completion_cue: false,
            interruption_cue: false,
            calibrated_confidence: confidence,
        };
        assert_eq!(
            listen_verdict(
                &billing,
                "the March one is wrong",
                Some(&read(0.9, "invoices"))
            ),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            listen_verdict(
                &billing,
                "the March one is wrong",
                Some(&read(0.4, "invoices"))
            ),
            turns::ListenVerdict::Quiet,
            "below the threshold"
        );
        assert_eq!(
            listen_verdict(
                &billing,
                "the March one is wrong",
                Some(&read(0.9, "weather"))
            ),
            turns::ListenVerdict::Quiet
        );
    }

    fn focus_signal(
        verdict: PerceiveFocusVerdict,
        confidence: f64,
        cues: &[&str],
    ) -> PerceiveFocusSignal {
        PerceiveFocusSignal {
            room: RoomId::new(2),
            message_id: MessageId::new(5),
            verdict,
            dialogue_act: Some("request".to_owned()),
            topic_cues: cues.iter().map(|s| (*s).to_owned()).collect(),
            step_completion_cue: false,
            interruption_cue: false,
            calibrated_confidence: confidence,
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
            PerceiveFocusVerdict::Accept,
            0.95,
            &[
                "with the team",
                "and for from that this your into only when not are all",
            ],
        );
        assert_eq!(
            listen_verdict(&architect, "checking in", Some(&stop_only)),
            turns::ListenVerdict::Quiet
        );
        assert_eq!(
            listen_verdict(&designer, "checking in", Some(&stop_only)),
            turns::ListenVerdict::Quiet
        );
    }

    #[test]
    fn listen_matches_domain_cues_and_stems_without_false_prefixes() {
        let (architect, designer) = sample_agents();

        let microkernel = focus_signal(
            PerceiveFocusVerdict::Accept,
            0.85,
            &["microkernel boundary"],
        );
        assert_eq!(
            listen_verdict(&architect, "let's split this module", Some(&microkernel)),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            listen_verdict(&designer, "let's split this module", Some(&microkernel)),
            turns::ListenVerdict::Quiet
        );

        let migration = focus_signal(PerceiveFocusVerdict::Accept, 0.85, &["database migration"]);
        assert_eq!(
            listen_verdict(&architect, "schema rollout", Some(&migration)),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            listen_verdict(&designer, "schema rollout", Some(&migration)),
            turns::ListenVerdict::Quiet
        );

        let frames = focus_signal(PerceiveFocusVerdict::Accept, 0.85, &["doop design frames"]);
        assert_eq!(
            listen_verdict(&designer, "can we tweak this layout?", Some(&frames)),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            listen_verdict(&architect, "can we tweak this layout?", Some(&frames)),
            turns::ListenVerdict::Quiet
        );

        let security = focus_signal(PerceiveFocusVerdict::Accept, 0.85, &["security audit"]);
        assert_eq!(
            listen_verdict(&architect, "review auth flow", Some(&security)),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            listen_verdict(&designer, "review auth flow", Some(&security)),
            turns::ListenVerdict::Quiet
        );

        // Non-inflectional prefix pairs must not match.
        let false_prefixes =
            focus_signal(PerceiveFocusVerdict::Accept, 0.9, &["statement checkout"]);
        assert_eq!(
            listen_verdict(&architect, "monthly review", Some(&false_prefixes)),
            turns::ListenVerdict::Quiet
        );
    }

    #[test]
    fn listen_responds_when_explicitly_named_without_signal() {
        let (architect, designer) = sample_agents();
        assert_eq!(
            listen_verdict(&architect, "can the architect check this?", None),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            listen_verdict(&designer, "can the architect check this?", None),
            turns::ListenVerdict::Quiet
        );
        assert_eq!(
            listen_verdict(&designer, "hey product designer, take a look", None),
            turns::ListenVerdict::Respond
        );
        assert_eq!(
            listen_verdict(&architect, "hey product designer, take a look", None),
            turns::ListenVerdict::Quiet
        );
    }

    #[test]
    fn listen_stays_quiet_below_threshold_or_on_non_accept_verdict() {
        let (architect, _) = sample_agents();
        let low_confidence = focus_signal(
            PerceiveFocusVerdict::Accept,
            0.59,
            &["microkernel boundary"],
        );
        assert_eq!(
            listen_verdict(&architect, "split module", Some(&low_confidence)),
            turns::ListenVerdict::Quiet
        );
        for verdict in [
            PerceiveFocusVerdict::Abstain,
            PerceiveFocusVerdict::Escalate,
            PerceiveFocusVerdict::Unavailable,
        ] {
            let signal = focus_signal(verdict, 0.99, &["microkernel boundary"]);
            assert_eq!(
                listen_verdict(&architect, "split module", Some(&signal)),
                turns::ListenVerdict::Quiet
            );
        }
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
            hop: 0,
            run_id: None,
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
}
