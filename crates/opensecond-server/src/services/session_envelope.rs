//! The static-prefix caching law (ADR 0045 Section 5): *a session's system prompt is static,
//! and it is frozen for the life of its session id. Everything that changes reaches the model as
//! user-turn content that is only ever appended.*
//!
//! - **The static prefix** ([`StaticPrefix`]) is the same for every room of one Agent on one
//!   engine and one build: the ember's rules, name and configured prompt, or a configured
//!   agent's own prompt. Its `agent` key covers only what the owner chose of it, so a renamed
//!   ember re-prefixes its sessions while a build that changes the server's rules does not.
//! - **Turn 1: the boot envelope.** The first turn of a session the ledger doesn't know starts
//!   with one `[Session]` block ([`boot_block`]): where the session runs and the rooms it can
//!   see, the owner's rules, the profile, and the cards around it (no recent messages, except as
//!   the handover of a session that lost its conversation).
//! - **Turn N: deltas.** A later turn starts with a labeled block for each thing that changed
//!   since the session was last shown it ([`deltas`]): `PROFILE_CHANGED`, `RULES_CHANGED`,
//!   `CARD_CHANGED`, `CHANNELS_CHANGED`, before the turn's `[Plugin Context]` and its text. What
//!   was shown is never withdrawn or rewritten, so the earlier turns stay a valid cached prefix.
//! - **The prefix ledger** (`prefix_ledger`) keeps, per engine session id, the exact prefix
//!   bytes ([`SessionEnvelope::frozen_prefix`]: every resume sends the stored bytes, not newly
//!   built ones) and what the session has seen ([`Seen`]), written once a turn is delivered.
//! - **[`PREFIX_EPOCH`]**: a security or correctness change to the static text bumps it; a
//!   session made under an older epoch is retired at its next turn
//!   ([`SessionEnvelope::is_retired`]): a new session, with the Scope's Card and its recent
//!   messages as the handover.
//!
//! The person's own words are never put inside these blocks: they come after them.

use opensecond_core::agents::AgentId;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use jiff::Timestamp;
use opensecond_core::tree::{Budget, CardEntry, ContextInput};
use opensecond_core::{Clock, RoomId};
use opensecond_db::{
    DbError, PrefixLedgerRow, PrefixLedgerStore, RoomStore, TaskStore, prefix_sha256,
};
use serde::{Deserialize, Serialize};

/// The static prefix's epoch: bumped when a security or correctness change to the static text
/// must reach sessions already running. A session made under an older one is retired at its
/// next turn.
pub const PREFIX_EPOCH: i64 = 2;

/// Maximum number of active task threads included in a session envelope.
pub const MAX_ACTIVE_THREADS: usize = 50;

/// The line a boot envelope starts with.
pub const SESSION_OPEN: &str = "[Session]";
/// The line a boot envelope ends with.
pub const SESSION_CLOSE: &str = "[/Session]";
/// How a delta block starts, before its label and `]`.
pub const UPDATE_OPEN: &str = "[Session update: ";
/// The line a delta block ends with.
pub const UPDATE_CLOSE: &str = "[/Session update]";

/// What the handover of a session retired for an older [`PREFIX_EPOCH`] starts with.
pub const RETIRED_PREFACE: &str = "(The server was updated and this conversation moved to a \
new session. This conversation's card and its latest messages:)";

/// What the handover after the engine compacted the conversation starts with.
pub const COMPACTED_PREFACE: &str = "(The session was compacted. Refreshed node context:)";

const PROFILE_CHANGED: &str =
    "(What you always know about the user changed since this session started. It is now:)";
const PROFILE_CLEARED: &str = "(What you always know about the user was cleared.)";
const RULES_CHANGED: &str =
    "(The owner's rules for you changed since this session started. They are now:)";
const RULES_CLEARED: &str = "(The owner's rules for you were all removed.)";
const CARDS_CHANGED: &str = "(These cards changed since you were last shown them:)";
const CHANNELS_CHANGED: &str = "(The rooms changed since you were last shown them.)";
const THREADS_CHANGED: &str = "(The active threads changed since you were last shown them.)";

/// The engine a session runs on, as the ledger names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    /// The agent CLI.
    Claude,
    /// An agent over the Agent Client Protocol.
    Acp,
}

impl Engine {
    /// The ledger's name for it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Acp => "acp",
        }
    }
}

/// What changed, as a delta block is labeled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeltaKind {
    /// What the assistant always knows about the owner.
    ProfileChanged,
    /// The owner's standing and trial rules.
    RulesChanged,
    /// A card in the session's context (its own, its parent's, Main's or a linked one).
    CardChanged,
    /// The rooms it can see (added, renamed or left).
    ChannelsChanged,
    /// The active Threads it can see (opened, renamed or closed).
    ThreadsChanged,
}

impl DeltaKind {
    /// The block's label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ProfileChanged => "PROFILE_CHANGED",
            Self::RulesChanged => "RULES_CHANGED",
            Self::CardChanged => "CARD_CHANGED",
            Self::ChannelsChanged => "CHANNELS_CHANGED",
            Self::ThreadsChanged => "THREADS_CHANGED",
        }
    }
}

/// A session's static system prompt, and the key of the Agent it runs as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticPrefix {
    /// The exact bytes.
    pub text: String,
    /// What the owner chose of it (the ember's name, the configured prompt; a configured agent's
    /// fingerprint), hashed: a session whose key differs is re-prefixed rather than replayed.
    pub agent: String,
}

impl StaticPrefix {
    /// `text`, as Agent `agent` runs it.
    #[must_use]
    pub fn new(text: String, agent: String) -> Self {
        Self { text, agent }
    }
}

/// The key `parts` make: a short hash of them, after `kind`.
#[must_use]
pub fn agent_key(kind: &str, parts: &[&str]) -> String {
    let joined = parts.join("\u{1f}");
    let hash = prefix_sha256(&joined);
    format!("{kind}:{}", &hash[..16])
}

/// The ledger's lane for `room`'s own session (the room's own Agent's lane).
#[must_use]
pub fn lane(room: RoomId) -> String {
    crate::services::agent_turns::direct_dm_lane(room, AgentId::MAIN).ledger_lane()
}

/// One card a session can be shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardView {
    /// The scope it is the card of.
    pub room: RoomId,
    /// How it is introduced (`This node's card (Atlas)`, `Main card`, …).
    pub label: String,
    /// Its text.
    pub summary: String,
    /// When it last changed.
    pub updated_at: Timestamp,
}

/// The changing state a session of a room is shown, as it is now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// The room the session runs in, and its name; none: nothing to show (a configured
    /// agent's room, which is shown nothing).
    pub here: Option<(RoomId, String)>,
    /// The rooms it can see, the one it is in included, by id.
    pub channels: BTreeMap<i64, String>,
    /// Active non-archived Threads it can see (ReBAC-filtered), by room id.
    pub threads: BTreeMap<i64, String>,
    /// The owner's rules, when there are any.
    pub rules: Option<String>,
    /// What it always knows about the owner, when there is a profile.
    pub profile: Option<String>,
    /// The cards around it: its own, its parent's, Main's and the linked ones.
    pub cards: Vec<CardView>,
    /// The assembled conversation context (the cards, and on a handover the recent messages).
    pub context: String,
}

/// What a session was last shown of the changing state: hashes, and the rooms and cards by id.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// The profile's hash.
    pub profile: Option<String>,
    /// The rules' hash.
    pub rules: Option<String>,
    /// The rooms, by id, with the names they had.
    pub channels: BTreeMap<i64, String>,
    /// Active non-archived Threads, by room id, with the names they had.
    #[serde(default)]
    pub threads: BTreeMap<i64, String>,
    /// The cards, by scope.
    pub cards: BTreeMap<i64, SeenCard>,
}

/// A card as a session was last shown it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenCard {
    /// When it had last changed (epoch millis).
    pub at: i64,
    /// A short hash of its text.
    pub sha: String,
}

fn hash_of(text: Option<&str>) -> Option<String> {
    text.map(prefix_sha256)
}

/// A card's own text, hashed: a renamed room is a `CHANNELS_CHANGED`, not a new card.
fn card_sha(card: &CardView) -> String {
    let hash = prefix_sha256(card.summary.trim());
    hash[..16].to_owned()
}

/// What `snapshot` shows, as the ledger keeps it.
#[must_use]
pub fn seen_of(snapshot: &Snapshot) -> Seen {
    Seen {
        profile: hash_of(snapshot.profile.as_deref()),
        rules: hash_of(snapshot.rules.as_deref()),
        channels: snapshot.channels.clone(),
        threads: snapshot.threads.clone(),
        cards: snapshot
            .cards
            .iter()
            .map(|card| {
                (
                    card.room.get(),
                    SeenCard {
                        at: card.updated_at.as_millisecond(),
                        sha: card_sha(card),
                    },
                )
            })
            .collect(),
    }
}

/// The body of a boot envelope: the rooms, the rules, the profile and the context; with
/// `handover`, the context is the handover's (`handover` and the card with recent messages).
/// Empty when `snapshot` has nothing to show.
#[must_use]
pub fn boot_body(snapshot: &Snapshot, handover: Option<&str>) -> String {
    let Some((room, name)) = &snapshot.here else {
        return String::new();
    };
    let mut body = format!(
        "Rooms: you are in {name}{}.",
        if *room == RoomId::MAIN {
            " (Main, the room the owner opens first)"
        } else {
            ""
        }
    );
    let others: Vec<&str> = snapshot
        .channels
        .iter()
        .filter(|(id, _)| **id != room.get())
        .map(|(_, name)| name.as_str())
        .collect();
    if !others.is_empty() {
        body.push_str(" The other rooms: ");
        body.push_str(&others.join(", "));
        body.push('.');
    }
    let active_threads: Vec<String> = snapshot
        .threads
        .iter()
        .filter(|(id, _)| **id != room.get())
        .map(|(id, name)| format!("{name} (thread-{id})"))
        .collect();
    if !active_threads.is_empty() {
        body.push_str(" Active threads: ");
        body.push_str(&format_thread_list(
            &active_threads,
            ", ",
            MAX_ACTIVE_THREADS,
        ));
        body.push('.');
    }
    if let Some(rules) = snapshot.rules.as_deref().map(str::trim)
        && !rules.is_empty()
    {
        body.push_str("\n\n");
        body.push_str(rules);
    }
    if let Some(about) = &snapshot.profile {
        body.push_str("\n\n");
        body.push_str(about);
    }
    let context = snapshot.context.trim();
    match handover {
        Some(note) => {
            body.push_str("\n\n");
            body.push_str(note);
            if !context.is_empty() {
                body.push('\n');
                body.push_str(context);
            }
        }
        None if !context.is_empty() => {
            body.push_str("\n\nConversation context:\n");
            body.push_str(context);
        }
        None => {}
    }
    body
}

/// The boot envelope for `snapshot`: one `[Session]` block; empty when it has nothing to show.
#[must_use]
pub fn boot_block(snapshot: &Snapshot, handover: Option<&str>) -> String {
    let body = boot_body(snapshot, handover);
    if body.is_empty() {
        return body;
    }
    format!("{SESSION_OPEN}\n{body}\n{SESSION_CLOSE}")
}

fn update_block(kind: DeltaKind, body: &str) -> String {
    format!("{UPDATE_OPEN}{}]\n{body}\n{UPDATE_CLOSE}", kind.label())
}

/// The delta blocks that bring a session that saw `seen` up to `snapshot`, in the order they
/// are sent: the profile, the rules, the cards, the rooms. None when nothing changed (or
/// `snapshot` has nothing to show).
#[must_use]
pub fn deltas(snapshot: &Snapshot, seen: &Seen) -> Vec<(DeltaKind, String)> {
    let mut out = Vec::new();
    let Some((room, _)) = &snapshot.here else {
        return out;
    };
    let now = seen_of(snapshot);
    if now.profile != seen.profile {
        let body = snapshot.profile.as_deref().map_or_else(
            || PROFILE_CLEARED.to_owned(),
            |about| format!("{PROFILE_CHANGED}\n{about}"),
        );
        out.push((
            DeltaKind::ProfileChanged,
            update_block(DeltaKind::ProfileChanged, &body),
        ));
    }
    if now.rules != seen.rules {
        let body = snapshot
            .rules
            .as_deref()
            .map(str::trim)
            .filter(|rules| !rules.is_empty())
            .map_or_else(
                || RULES_CLEARED.to_owned(),
                |rules| format!("{RULES_CHANGED}\n{rules}"),
            );
        out.push((
            DeltaKind::RulesChanged,
            update_block(DeltaKind::RulesChanged, &body),
        ));
    }
    if let Some(body) = cards_delta(snapshot, seen, &now) {
        out.push((
            DeltaKind::CardChanged,
            update_block(DeltaKind::CardChanged, &body),
        ));
    }
    if let Some(body) = channels_delta(*room, &snapshot.channels, &seen.channels) {
        out.push((
            DeltaKind::ChannelsChanged,
            update_block(DeltaKind::ChannelsChanged, &body),
        ));
    }
    if let Some(body) = threads_delta(*room, &snapshot.threads, &seen.threads) {
        out.push((
            DeltaKind::ThreadsChanged,
            update_block(DeltaKind::ThreadsChanged, &body),
        ));
    }
    out
}

fn format_thread_list(items: &[String], sep: &str, max: usize) -> String {
    if items.len() <= max {
        return items.join(sep);
    }
    format!(
        "{} (and {} more)",
        items[..max].join(sep),
        items.len() - max
    )
}

fn threads_delta(
    room: RoomId,
    now: &BTreeMap<i64, String>,
    seen: &BTreeMap<i64, String>,
) -> Option<String> {
    if now == seen {
        return None;
    }
    let mut lines = vec![THREADS_CHANGED.to_owned()];
    let added: Vec<String> = now
        .iter()
        .filter(|(id, _)| **id != room.get() && !seen.contains_key(id))
        .map(|(id, name)| format!("{name} (thread-{id})"))
        .collect();
    if !added.is_empty() {
        lines.push(format!(
            "Opened threads: {}.",
            format_thread_list(&added, ", ", MAX_ACTIVE_THREADS)
        ));
    }
    let renamed: Vec<String> = now
        .iter()
        .filter(|(id, _)| **id != room.get())
        .filter_map(|(id, name)| {
            seen.get(id)
                .filter(|was| *was != name)
                .map(|was| format!("{was} is now {name} (thread-{id})"))
        })
        .collect();
    if !renamed.is_empty() {
        lines.push(format!(
            "Renamed threads: {}.",
            format_thread_list(&renamed, "; ", MAX_ACTIVE_THREADS)
        ));
    }
    let closed: Vec<String> = seen
        .iter()
        .filter(|(id, _)| **id != room.get() && !now.contains_key(id))
        .map(|(id, name)| format!("{name} (thread-{id})"))
        .collect();
    if !closed.is_empty() {
        lines.push(format!(
            "Closed threads: {}.",
            format_thread_list(&closed, ", ", MAX_ACTIVE_THREADS)
        ));
    }
    (lines.len() > 1).then(|| lines.join("\n"))
}

fn cards_delta(snapshot: &Snapshot, seen: &Seen, now: &Seen) -> Option<String> {
    let changed: Vec<&CardView> = snapshot
        .cards
        .iter()
        .filter(|card| {
            seen.cards
                .get(&card.room.get())
                .is_none_or(|was| Some(&was.sha) != now.cards.get(&card.room.get()).map(|c| &c.sha))
        })
        .collect();
    let gone: Vec<i64> = seen
        .cards
        .keys()
        .filter(|id| !now.cards.contains_key(id))
        .copied()
        .collect();
    if changed.is_empty() && gone.is_empty() {
        return None;
    }
    let mut body = CARDS_CHANGED.to_owned();
    for card in changed {
        body.push_str("\n\n");
        body.push_str(&card.label);
        body.push_str(":\n");
        body.push_str(card.summary.trim());
    }
    if !gone.is_empty() {
        let names: Vec<String> = gone
            .iter()
            .map(|id| {
                snapshot
                    .channels
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| format!("Room {id}"))
            })
            .collect();
        body.push_str("\n\nNo longer in this conversation's context: ");
        body.push_str(&names.join(", "));
        body.push('.');
    }
    Some(body)
}

fn channels_delta(
    room: RoomId,
    now: &BTreeMap<i64, String>,
    seen: &BTreeMap<i64, String>,
) -> Option<String> {
    if now == seen {
        return None;
    }
    let mut lines = vec![CHANNELS_CHANGED.to_owned()];
    if let (Some(was), Some(is)) = (seen.get(&room.get()), now.get(&room.get()))
        && was != is
    {
        lines.push(format!("This room is now called {is}."));
    }
    let added: Vec<&str> = now
        .iter()
        .filter(|(id, _)| !seen.contains_key(id))
        .map(|(_, name)| name.as_str())
        .collect();
    if !added.is_empty() {
        lines.push(format!("New rooms: {}.", added.join(", ")));
    }
    let renamed: Vec<String> = now
        .iter()
        .filter(|(id, _)| **id != room.get())
        .filter_map(|(id, name)| {
            seen.get(id)
                .filter(|was| *was != name)
                .map(|was| format!("{was} is now {name}"))
        })
        .collect();
    if !renamed.is_empty() {
        lines.push(format!("Renamed: {}.", renamed.join("; ")));
    }
    let left: Vec<&str> = seen
        .iter()
        .filter(|(id, _)| !now.contains_key(id))
        .map(|(_, name)| name.as_str())
        .collect();
    if !left.is_empty() {
        lines.push(format!("No longer there: {}.", left.join(", ")));
    }
    Some(lines.join("\n"))
}

/// `envelope` (blocks, or nothing), then the turn's `text`.
#[must_use]
pub fn wrap(envelope: &str, text: &str) -> String {
    if envelope.is_empty() {
        text.to_owned()
    } else {
        format!("{envelope}\n\n{text}")
    }
}

/// `text` without the boot envelope and delta blocks it starts with: the turn's own text.
#[must_use]
pub fn strip(text: &str) -> &str {
    let mut rest = text;
    loop {
        let close = if rest.starts_with(SESSION_OPEN) {
            SESSION_CLOSE
        } else if rest.starts_with(UPDATE_OPEN) {
            UPDATE_CLOSE
        } else {
            return rest;
        };
        let Some(end) = rest.find(&format!("\n{close}")) else {
            return rest;
        };
        rest = rest[end + 1 + close.len()..].trim_start_matches('\n');
    }
}

/// What a turn is to be sent before its text, and what the session will then have seen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prepared {
    /// The blocks, or nothing.
    pub text: String,
    /// What the session will have seen once the turn is delivered; none: nothing to record
    /// (the state couldn't be read, or the session is shown nothing).
    pub seen: Option<Seen>,
    /// Whether it is a boot envelope (else deltas, or nothing).
    pub boot: bool,
}

/// What a session's system prompt is to be when it starts or resumes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frozen {
    /// The bytes the ledger kept for it.
    Stored(String),
    /// The newly built prefix: a new session, one the ledger doesn't know, or one whose
    /// Agent the owner changed.
    Built,
    /// Made under an older [`PREFIX_EPOCH`]: it is to be retired.
    Retire,
}

/// Where the ledger lives: the database, or (without one, in tests of a bare assistant)
/// memory.
#[derive(Clone, Debug)]
pub enum Ledger {
    /// The `prefix_ledger` table.
    Db(PrefixLedgerStore),
    /// A map in memory, shared by clones.
    Memory(Arc<Mutex<HashMap<String, PrefixLedgerRow>>>),
}

impl Default for Ledger {
    fn default() -> Self {
        Self::Memory(Arc::default())
    }
}

impl Ledger {
    async fn get(&self, session_id: &str) -> Result<Option<PrefixLedgerRow>, DbError> {
        match self {
            Self::Db(store) => store.get(session_id).await,
            Self::Memory(map) => Ok(map
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(session_id)
                .cloned()),
        }
    }

    async fn put(&self, row: PrefixLedgerRow) -> Result<(), DbError> {
        match self {
            Self::Db(store) => store.put(&row).await,
            Self::Memory(map) => {
                let mut row = row;
                row.prefix_sha256 = prefix_sha256(&row.prefix_text);
                map.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(row.session_id.clone(), row);
                Ok(())
            }
        }
    }

    async fn remove(&self, session_id: &str) -> Result<bool, DbError> {
        match self {
            Self::Db(store) => store.remove(session_id).await,
            Self::Memory(map) => Ok(map
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(session_id)
                .is_some()),
        }
    }
}

/// Reads the changing state a session is shown and keeps the ledger.
#[derive(Clone)]
pub struct SessionEnvelope {
    rooms: RoomStore,
    tasks: Option<TaskStore>,
    rules: Option<crate::services::learning::LearningService>,
    profile: Option<crate::services::profile::ProfileService>,
    nodes: Option<crate::services::nodes::NodeService>,
    ledger: Ledger,
    clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for SessionEnvelope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionEnvelope")
            .field("ledger", &self.ledger)
            .finish_non_exhaustive()
    }
}

impl SessionEnvelope {
    /// Reads rooms from `rooms`, the rules, the profile and the cards when given, and keeps
    /// `ledger`.
    #[must_use]
    pub fn new(
        rooms: RoomStore,
        rules: Option<crate::services::learning::LearningService>,
        profile: Option<crate::services::profile::ProfileService>,
        nodes: Option<crate::services::nodes::NodeService>,
        ledger: Ledger,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            rooms,
            tasks: None,
            rules,
            profile,
            nodes,
            ledger,
            clock,
        }
    }

    /// Attaches [`TaskStore`] so open task threads are filtered to active work statuses without a
    /// Core→Plugin SQL JOIN.
    #[must_use]
    pub fn with_tasks(mut self, tasks: TaskStore) -> Self {
        self.tasks = Some(tasks);
        self
    }

    /// The state a session of the default agent in `room` is shown now; with `handover`, its
    /// context holds the recent messages too.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the rooms, the rules or the cards could not be read.
    pub async fn snapshot(&self, room: RoomId, handover: bool) -> Result<Snapshot, DbError> {
        self.snapshot_for_agent(room, &AgentId::MAIN, handover)
            .await
    }

    /// The state a session of `actor` in `room` is shown now; with `handover`, its context holds
    /// the recent messages visible to `actor` too.
    ///
    /// Cross-Space Guests receive strictly their assigned channel, zero host-Space rules,
    /// profile, threads, or sibling channels.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the rooms, the rules or the cards could not be read.
    pub async fn snapshot_for_agent(
        &self,
        room: RoomId,
        actor: &AgentId,
        handover: bool,
    ) -> Result<Snapshot, DbError> {
        self.snapshot_for_agent_with_scope(room, actor, handover, None)
            .await
    }

    /// [`Self::snapshot_for_agent`] reusing an already loaded [`crate::services::scopes::ScopeSnapshot`]
    /// so turn setup does not re-query the scope graph.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the rooms, the rules or the cards could not be read.
    pub async fn snapshot_for_agent_with_scope(
        &self,
        room: RoomId,
        actor: &AgentId,
        handover: bool,
        scope: Option<&crate::services::scopes::ScopeSnapshot>,
    ) -> Result<Snapshot, DbError> {
        let rooms = self.rooms.list().await?;
        let here = rooms.iter().find(|known| known.id == room);
        let name = here.map_or_else(|| format!("Room {room}"), |known| known.name.clone());
        let project = here.and_then(|known| known.project);
        let mut channels: BTreeMap<i64, String> = rooms
            .iter()
            .filter(|known| known.task.is_none())
            .map(|known| (known.id.get(), known.name.clone()))
            .collect();
        channels.insert(room.get(), name.clone());
        let open_threads = self.rooms.open_thread_rooms().await?;
        let active_thread_ids = match &self.tasks {
            Some(tasks) => tasks.filter_active_thread_ids(&open_threads).await?,
            None => open_threads.into_iter().map(|(id, _)| id).collect(),
        };
        let room_names: HashMap<i64, &str> = rooms
            .iter()
            .map(|known| (known.id.get(), known.name.as_str()))
            .collect();
        let mut threads: BTreeMap<i64, String> = active_thread_ids
            .iter()
            .filter_map(|id| {
                room_names
                    .get(&id.get())
                    .map(|name| (id.get(), (*name).to_owned()))
            })
            .collect();
        // Reuse the caller's scope snapshot when available; otherwise build one audience snapshot
        // and reuse it for guest isolation, channel visibility, memory partitions, and cards.
        let audience = match scope {
            Some(snap) => snap.audience(),
            None => match &self.nodes {
                Some(nodes) => nodes.audience().await?,
                None => None,
            },
        };
        let is_guest = audience
            .as_ref()
            .is_some_and(|aud| aud.is_guest_in(room, actor));
        if is_guest {
            channels.retain(|id, _| *id == room.get());
            threads.clear();
            let (cards, context) = self
                .snapshot_cards_and_context_for_agent(room, actor, handover, audience.as_ref())
                .await?;
            return Ok(Snapshot {
                here: Some((room, name)),
                channels,
                threads,
                rules: None,
                profile: None,
                cards,
                context,
            });
        }
        let rules = self.snapshot_rules(room).await;
        let (space_memory, active_space) = if self.nodes.is_some() {
            filter_visible_rooms_and_memory(
                room,
                actor,
                audience.as_ref(),
                &mut channels,
                &mut threads,
            )
        } else {
            (true, None)
        };
        if threads.len() > MAX_ACTIVE_THREADS {
            threads = active_thread_ids
                .iter()
                .filter_map(|id| {
                    let key = id.get();
                    threads.get(&key).map(|name| (key, name.clone()))
                })
                .take(MAX_ACTIVE_THREADS)
                .collect();
        }
        let profile = self
            .snapshot_profile(room, project, space_memory, active_space)
            .await;
        let (cards, context) = self
            .snapshot_cards_and_context_for_agent(room, actor, handover, audience.as_ref())
            .await?;
        Ok(Snapshot {
            here: Some((room, name)),
            channels,
            threads,
            rules,
            profile,
            cards,
            context,
        })
    }

    async fn snapshot_rules(&self, room: RoomId) -> Option<String> {
        let learning = self.rules.as_ref()?;
        match learning.rules_text().await {
            Ok(text) => {
                let text = text.trim();
                (!text.is_empty()).then(|| text.to_owned())
            }
            Err(error) => {
                tracing::warn!(%room, %error, "the standing rules could not be read");
                None
            }
        }
    }

    async fn snapshot_profile(
        &self,
        room: RoomId,
        project: Option<opensecond_core::task::ProjectId>,
        space_memory: bool,
        active_space: Option<opensecond_core::SpaceId>,
    ) -> Option<String> {
        if !space_memory {
            return None;
        }
        let profile = self.profile.as_ref()?;
        match profile.for_prompt_in_space(project, active_space).await {
            Ok(about) => Some(about),
            Err(error) => {
                tracing::warn!(%room, %error, "the owner's profile could not be made");
                None
            }
        }
    }

    async fn snapshot_cards_and_context_for_agent(
        &self,
        room: RoomId,
        actor: &AgentId,
        handover: bool,
        audience: Option<&opensecond_core::scope::Audience>,
    ) -> Result<(Vec<CardView>, String), DbError> {
        let Some(nodes) = &self.nodes else {
            return Ok((Vec::new(), String::new()));
        };
        let budget = if handover {
            Budget::default()
        } else {
            Budget {
                max_recents: 0,
                ..Budget::default()
            }
        };
        match nodes
            .start_context_input_for_agent_with_audience(room, actor, budget, audience)
            .await?
        {
            Some(input) => Ok((
                cards_of(&input),
                opensecond_core::tree::assemble_context(&input, &budget).text,
            )),
            None => Ok((Vec::new(), String::new())),
        }
    }

    /// The legacy system prompt's room part for `room` (the boot envelope's body, unwrapped),
    /// for engines that still take everything in the system prompt (a hut's session).
    ///
    /// # Errors
    ///
    /// [`DbError`] when the state could not be read.
    pub async fn inline_context(&self, room: RoomId) -> Result<String, DbError> {
        Ok(boot_body(&self.snapshot(room, false).await?, None))
    }

    /// What a session `session_id` (none: a new one) starts or resumes with, given the
    /// prefix `built` now.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the ledger could not be read.
    pub async fn frozen_prefix(
        &self,
        session_id: Option<&str>,
        built: &StaticPrefix,
    ) -> Result<Frozen, DbError> {
        let Some(id) = session_id else {
            return Ok(Frozen::Built);
        };
        Ok(match self.ledger.get(id).await? {
            None => Frozen::Built,
            Some(row) if row.prefix_epoch < PREFIX_EPOCH => Frozen::Retire,
            Some(row) if row.agent != built.agent => Frozen::Built,
            Some(row) => Frozen::Stored(row.prefix_text),
        })
    }

    /// The bytes a session `session_id` starts or resumes with: the stored ones when the
    /// ledger keeps them for the same Agent, else `built`'s.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the ledger could not be read.
    pub async fn prefix_text(
        &self,
        session_id: Option<&str>,
        built: &StaticPrefix,
    ) -> Result<String, DbError> {
        Ok(match self.frozen_prefix(session_id, built).await? {
            Frozen::Stored(text) => text,
            Frozen::Built | Frozen::Retire => built.text.clone(),
        })
    }

    /// Whether `session_id` was made under an older [`PREFIX_EPOCH`] and is to be retired.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the ledger could not be read.
    pub async fn is_retired(&self, session_id: &str) -> Result<bool, DbError> {
        Ok(self
            .ledger
            .get(session_id)
            .await?
            .is_some_and(|row| row.prefix_epoch < PREFIX_EPOCH))
    }

    /// What a turn of `room`'s session `session_id` (none: one not yet known) is to start
    /// with: deltas when the ledger knows the session, else a boot envelope; with
    /// `handover`, always a boot envelope holding it. Failures are logged, and the turn goes
    /// without.
    pub async fn prepare(
        &self,
        room: RoomId,
        session_id: Option<&str>,
        handover: Option<&str>,
    ) -> Prepared {
        self.prepare_for_agent(room, &AgentId::MAIN, session_id, handover)
            .await
    }

    /// What a turn of `actor`'s session `session_id` in `room` starts with.
    pub async fn prepare_for_agent(
        &self,
        room: RoomId,
        actor: &AgentId,
        session_id: Option<&str>,
        handover: Option<&str>,
    ) -> Prepared {
        self.prepare_for_agent_with_scope(room, actor, session_id, handover, None)
            .await
    }

    /// [`Self::prepare_for_agent`] reusing an already loaded [`crate::services::scopes::ScopeSnapshot`].
    pub async fn prepare_for_agent_with_scope(
        &self,
        room: RoomId,
        actor: &AgentId,
        session_id: Option<&str>,
        handover: Option<&str>,
        scope: Option<&crate::services::scopes::ScopeSnapshot>,
    ) -> Prepared {
        match self
            .try_prepare_for_agent(room, actor, session_id, handover, scope)
            .await
        {
            Ok(prepared) => prepared,
            Err(error) => {
                tracing::warn!(%room, %actor, %error, "the session's envelope could not be made");
                Prepared::default()
            }
        }
    }

    async fn try_prepare_for_agent(
        &self,
        room: RoomId,
        actor: &AgentId,
        session_id: Option<&str>,
        handover: Option<&str>,
        scope: Option<&crate::services::scopes::ScopeSnapshot>,
    ) -> Result<Prepared, DbError> {
        let row = match (handover, session_id) {
            (None, Some(id)) => self.ledger.get(id).await?,
            _ => None,
        };
        let snapshot = self
            .snapshot_for_agent_with_scope(room, actor, handover.is_some(), scope)
            .await?;
        let seen = Some(seen_of(&snapshot));
        Ok(match row {
            Some(row) => {
                let was = seen_from_row(&row);
                let blocks: Vec<String> = deltas(&snapshot, &was)
                    .into_iter()
                    .map(|(_, block)| block)
                    .collect();
                Prepared {
                    text: blocks.join("\n\n"),
                    seen,
                    boot: false,
                }
            }
            None => Prepared {
                text: boot_block(&snapshot, handover),
                seen,
                boot: true,
            },
        })
    }

    /// Keeps, for the session `session_id` on `engine` running on `lane`, the prefix it runs
    /// with and what it has now seen (`seen`: none keeps what it had). An unchanged row is not
    /// written.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the ledger could not be read or written.
    pub async fn record(
        &self,
        session_id: &str,
        engine: Engine,
        lane: &opensecond_core::execution::ExecutionLaneKey,
        prefix: &StaticPrefix,
        seen: Option<&Seen>,
    ) -> Result<(), DbError> {
        let now = self.clock.now();
        let existing = self.ledger.get(session_id).await?;
        let kept_seen = existing.as_ref().map_or_default(seen_from_row);
        let seen = seen.unwrap_or(&kept_seen);
        let (created_at, epoch) = match &existing {
            Some(row) if row.prefix_text == prefix.text => (row.created_at, row.prefix_epoch),
            Some(row) => (row.created_at, PREFIX_EPOCH),
            None => (now, PREFIX_EPOCH),
        };
        let row = PrefixLedgerRow {
            session_id: session_id.to_owned(),
            engine: engine.as_str().to_owned(),
            agent: prefix.agent.clone(),
            lane: lane.ledger_lane(),
            prefix_epoch: epoch,
            prefix_sha256: prefix_sha256(&prefix.text),
            prefix_text: prefix.text.clone(),
            seen_profile: seen.profile.clone(),
            seen_rules: seen.rules.clone(),
            seen_channels: Some(encode_seen_rooms(&seen.channels, &seen.threads)),
            seen_cards: Some(serde_json::to_string(&seen.cards).unwrap_or_default()),
            created_at,
            updated_at: now,
        };
        let unchanged = existing.as_ref().is_some_and(|old| {
            let same = PrefixLedgerRow {
                updated_at: old.updated_at,
                ..row.clone()
            };
            same == *old
        });
        if unchanged {
            return Ok(());
        }
        self.ledger.put(row).await
    }

    /// [`Self::record`], logged on failure.
    pub async fn record_logged(
        &self,
        session_id: &str,
        engine: Engine,
        lane: &opensecond_core::execution::ExecutionLaneKey,
        prefix: &StaticPrefix,
        seen: Option<&Seen>,
    ) {
        if let Err(error) = self.record(session_id, engine, lane, prefix, seen).await {
            tracing::warn!(%lane, session = session_id, %error, "the prefix ledger wasn't written");
        }
    }

    /// Forgets `session_id`'s row (a session that ended for good), logged on failure.
    pub async fn forget(&self, session_id: &str) {
        if let Err(error) = self.ledger.remove(session_id).await {
            tracing::warn!(session = session_id, %error, "the prefix ledger row wasn't removed");
        }
    }

    /// The ledger's row of `session_id`, if it has one.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the ledger could not be read.
    pub async fn row(&self, session_id: &str) -> Result<Option<PrefixLedgerRow>, DbError> {
        self.ledger.get(session_id).await
    }
}

#[derive(Serialize)]
struct SplitRooms<'a> {
    channels: &'a BTreeMap<i64, String>,
    threads: &'a BTreeMap<i64, String>,
}

fn encode_seen_rooms(channels: &BTreeMap<i64, String>, threads: &BTreeMap<i64, String>) -> String {
    if threads.is_empty() {
        serde_json::to_string(channels).unwrap_or_default()
    } else {
        serde_json::to_string(&SplitRooms { channels, threads }).unwrap_or_default()
    }
}

/// What `row` says its session has seen (an unreadable part: nothing seen of it).
fn seen_from_row(row: &PrefixLedgerRow) -> Seen {
    let (channels, threads) = row
        .seen_channels
        .as_deref()
        .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .map_or_else(Default::default, |value| {
            if let Some(obj) = value.as_object()
                && obj
                    .get("channels")
                    .is_some_and(serde_json::Value::is_object)
                && obj.get("threads").is_some_and(serde_json::Value::is_object)
            {
                let channels = obj
                    .get("channels")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                let threads = obj
                    .get("threads")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                (channels, threads)
            } else {
                let channels = serde_json::from_value(value).unwrap_or_default();
                (channels, BTreeMap::new())
            }
        });
    Seen {
        profile: row.seen_profile.clone(),
        rules: row.seen_rules.clone(),
        channels,
        threads,
        cards: row
            .seen_cards
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default(),
    }
}

/// The cards of `input`, each once, as they are introduced in the assembled context.
fn filter_visible_rooms_and_memory(
    room: RoomId,
    actor: &AgentId,
    audience: Option<&opensecond_core::scope::Audience>,
    channels: &mut BTreeMap<i64, String>,
    threads: &mut BTreeMap<i64, String>,
) -> (bool, Option<opensecond_core::SpaceId>) {
    let Some(audience) = audience else {
        return (false, None);
    };
    if let Ok(subject) = opensecond_core::scope::agent_scope_subject(actor) {
        let can_view = |id: &i64| {
            let rid = RoomId::new(*id);
            *id == room.get()
                || (audience.meta(rid).is_some()
                    && audience.check(
                        &subject,
                        opensecond_core::scope::ScopePermission::CanView,
                        rid,
                    ))
        };
        channels.retain(|id, _| can_view(id));
        threads.retain(|id, _| can_view(id));
    }
    let partitions = audience.agent_memory_partitions(room, actor);
    let active_space = partitions.iter().find_map(|p| match p {
        opensecond_core::scope::MemoryPartition::Space(s) => Some(*s),
        _ => None,
    });
    (active_space.is_some(), active_space)
}

fn cards_of(input: &ContextInput) -> Vec<CardView> {
    let mut out: Vec<CardView> = Vec::new();
    let mut push = |card: &CardEntry, label: String| {
        if !out.iter().any(|known| known.room == card.room) {
            out.push(CardView {
                room: card.room,
                label,
                summary: card.summary.clone(),
                updated_at: card.updated_at,
            });
        }
    };
    if let Some(own) = &input.own_card {
        push(own, format!("This node's card ({})", own.name));
    }
    if let Some(parent) = &input.parent_card {
        push(parent, format!("Parent node's card ({})", parent.name));
    }
    if let Some(main) = &input.main_card {
        push(main, "Main card".to_owned());
    }
    for linked in &input.linked_cards {
        push(
            &linked.card,
            format!("Linked node {} [{}]", linked.card.name, linked.kind),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: i64) -> Timestamp {
        Timestamp::from_millisecond(ms).unwrap_or(Timestamp::UNIX_EPOCH)
    }

    fn snapshot() -> Snapshot {
        Snapshot {
            here: Some((RoomId::new(2), "Atlas".to_owned())),
            channels: BTreeMap::from([
                (1, "Main".to_owned()),
                (2, "Atlas".to_owned()),
                (3, "Home".to_owned()),
            ]),
            threads: BTreeMap::new(),
            rules: Some("Rules: be brief.".to_owned()),
            profile: Some("About the user: likes tea.".to_owned()),
            cards: vec![
                CardView {
                    room: RoomId::new(2),
                    label: "This node's card (Atlas)".to_owned(),
                    summary: "Ships Friday.".to_owned(),
                    updated_at: at(10),
                },
                CardView {
                    room: RoomId::new(3),
                    label: "Linked node Home [informs]".to_owned(),
                    summary: "Moving house.".to_owned(),
                    updated_at: at(20),
                },
            ],
            context: "This node's card (Atlas):\nShips Friday.".to_owned(),
        }
    }

    #[test]
    fn a_boot_block_has_the_rooms_rules_profile_and_context_in_one_session_block() {
        let block = boot_block(&snapshot(), None);
        assert!(
            block.starts_with("[Session]\nRooms: you are in Atlas. The other rooms: Main, Home.")
        );
        assert!(block.contains("\n\nRules: be brief.\n\nAbout the user: likes tea.\n\n"));
        assert!(block.contains("Conversation context:\nThis node's card (Atlas):\nShips Friday."));
        assert!(block.ends_with("\n[/Session]"));
        assert_eq!(block.matches("[Session]").count(), 1);
        // A handover replaces the context's heading with its note.
        let handover = boot_block(&snapshot(), Some(RETIRED_PREFACE));
        assert!(handover.contains(&format!("{RETIRED_PREFACE}\nThis node's card (Atlas)")));
        assert!(!handover.contains("Conversation context:"));
        // Nothing to show (a configured agent's room): no block.
        assert_eq!(boot_block(&Snapshot::default(), None), "");
    }

    #[test]
    fn nothing_changed_is_no_delta() {
        let now = snapshot();
        assert_eq!(deltas(&now, &seen_of(&now)), Vec::new());
    }

    #[test]
    fn each_change_is_exactly_one_labeled_block() {
        let before = snapshot();
        let seen = seen_of(&before);
        let one = |after: &Snapshot, kind: DeltaKind| {
            let found = deltas(after, &seen);
            assert_eq!(found.len(), 1, "{found:?}");
            assert_eq!(found[0].0, kind);
            assert!(
                found[0]
                    .1
                    .starts_with(&format!("[Session update: {}]\n", kind.label()))
            );
            assert!(found[0].1.ends_with("\n[/Session update]"));
            found[0].1.clone()
        };

        let mut profile = before.clone();
        profile.profile = Some("About the user: likes coffee now.".to_owned());
        let block = one(&profile, DeltaKind::ProfileChanged);
        assert!(block.contains(PROFILE_CHANGED) && block.contains("likes coffee now"));

        let mut rules = before.clone();
        rules.rules = Some("Rules: be brief. Never on Sundays.".to_owned());
        assert!(one(&rules, DeltaKind::RulesChanged).contains("Never on Sundays."));

        let mut card = before.clone();
        card.cards[0].summary = "Ships Monday.".to_owned();
        card.cards[0].updated_at = at(30);
        let block = one(&card, DeltaKind::CardChanged);
        assert!(block.contains("This node's card (Atlas):\nShips Monday."));
        assert!(
            !block.contains("Moving house."),
            "only the card that changed"
        );

        let mut linked = before.clone();
        linked.cards[1].summary = "Moved.".to_owned();
        assert!(
            one(&linked, DeltaKind::CardChanged).contains("Linked node Home [informs]:\nMoved.")
        );

        let mut added = before.clone();
        added.channels.insert(4, "Garden".to_owned());
        assert!(one(&added, DeltaKind::ChannelsChanged).contains("New rooms: Garden."));

        let mut renamed = before.clone();
        renamed.channels.insert(3, "House".to_owned());
        assert!(one(&renamed, DeltaKind::ChannelsChanged).contains("Renamed: Home is now House."));

        let mut here = before.clone();
        here.channels.insert(2, "Atlas 2".to_owned());
        assert!(
            one(&here, DeltaKind::ChannelsChanged).contains("This room is now called Atlas 2.")
        );
    }

    #[test]
    fn several_changes_come_in_the_law_s_order() {
        let before = snapshot();
        let seen = seen_of(&before);
        let mut after = before;
        after.channels.insert(4, "Garden".to_owned());
        after.cards[0].summary = "New.".to_owned();
        after.rules = None;
        after.profile = Some("About the user: new.".to_owned());
        let kinds: Vec<DeltaKind> = deltas(&after, &seen).into_iter().map(|(k, _)| k).collect();
        assert_eq!(
            kinds,
            [
                DeltaKind::ProfileChanged,
                DeltaKind::RulesChanged,
                DeltaKind::CardChanged,
                DeltaKind::ChannelsChanged
            ]
        );
    }

    #[test]
    fn the_turn_s_own_text_follows_the_blocks_and_is_never_inside_them() {
        let boot = boot_block(&snapshot(), None);
        let sent = wrap(&boot, "[Session] hello");
        assert_eq!(strip(&sent), "[Session] hello");
        let mut after = snapshot();
        after.rules = None;
        after.channels.insert(9, "New".to_owned());
        let blocks: Vec<String> = deltas(&after, &seen_of(&snapshot()))
            .into_iter()
            .map(|(_, b)| b)
            .collect();
        let sent = wrap(&blocks.join("\n\n"), "Hi");
        assert_eq!(strip(&sent), "Hi");
        assert_eq!(wrap("", "Hi"), "Hi");
        assert_eq!(strip("Hi"), "Hi");
    }

    #[test]
    fn seen_round_trips_through_the_ledger_s_json() {
        let seen = seen_of(&snapshot());
        let row = PrefixLedgerRow {
            session_id: "s".to_owned(),
            engine: "claude".to_owned(),
            agent: "a".to_owned(),
            lane: lane(RoomId::new(2)),
            prefix_epoch: PREFIX_EPOCH,
            prefix_sha256: String::new(),
            prefix_text: String::new(),
            seen_profile: seen.profile.clone(),
            seen_rules: seen.rules.clone(),
            seen_channels: Some(encode_seen_rooms(&seen.channels, &seen.threads)),
            seen_cards: Some(serde_json::to_string(&seen.cards).unwrap_or_default()),
            created_at: at(0),
            updated_at: at(0),
        };
        assert_eq!(seen_from_row(&row), seen);
    }

    #[test]
    fn an_agent_key_covers_only_its_parts() {
        let a = agent_key("ember", &["plans", "Ada", ""]);
        assert_eq!(a, agent_key("ember", &["plans", "Ada", ""]));
        assert_ne!(a, agent_key("ember", &["plans", "Bo", ""]));
        assert!(a.starts_with("ember:"));
    }

    #[test]
    fn prefix_epoch_is_two_and_threads_delta_plus_legacy_rooms_round_trip() {
        assert_eq!(PREFIX_EPOCH, 2);
        let mut snap = snapshot();
        snap.threads.insert(84, "Audit".to_owned());
        let boot = boot_body(&snap, None);
        assert!(
            boot.contains("Active threads: Audit (thread-84)."),
            "{boot}"
        );
        let seen = seen_of(&snap);

        // Opened, renamed, closed.
        let mut opened = snap.clone();
        opened.threads.insert(90, "Bench".to_owned());
        let d_open = deltas(&opened, &seen);
        assert!(
            d_open
                .iter()
                .any(|(k, b)| *k == DeltaKind::ThreadsChanged && b.contains("Bench (thread-90)")),
            "{d_open:?}"
        );
        let mut renamed = snap.clone();
        renamed.threads.insert(84, "Audit v2".to_owned());
        let d_ren = deltas(&renamed, &seen);
        assert!(
            d_ren.iter().any(|(k, b)| *k == DeltaKind::ThreadsChanged
                && b.contains("Audit is now Audit v2 (thread-84)")),
            "{d_ren:?}"
        );
        let mut closed = snap.clone();
        closed.threads.clear();
        let d_close = deltas(&closed, &seen);
        assert!(
            d_close
                .iter()
                .any(|(k, b)| *k == DeltaKind::ThreadsChanged && b.contains("Audit (thread-84)")),
            "{d_close:?}"
        );

        // Split JSON round-trip and legacy flat-map decoding.
        let split_row = PrefixLedgerRow {
            session_id: "s".to_owned(),
            engine: "claude".to_owned(),
            agent: "a".to_owned(),
            lane: lane(RoomId::new(2)),
            prefix_epoch: PREFIX_EPOCH,
            prefix_sha256: String::new(),
            prefix_text: String::new(),
            seen_profile: seen.profile.clone(),
            seen_rules: seen.rules.clone(),
            seen_channels: Some(encode_seen_rooms(&seen.channels, &seen.threads)),
            seen_cards: Some(serde_json::to_string(&seen.cards).unwrap_or_default()),
            created_at: at(0),
            updated_at: at(0),
        };
        assert_eq!(seen_from_row(&split_row).threads, snap.threads);

        let legacy_row = PrefixLedgerRow {
            seen_channels: Some(serde_json::to_string(&seen.channels).unwrap_or_default()),
            ..split_row
        };
        let legacy_seen = seen_from_row(&legacy_row);
        assert_eq!(legacy_seen.channels, seen.channels);
        assert!(legacy_seen.threads.is_empty());
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "sets up channels, private agent, guest thread, cards, and profile to verify snapshot reuse"
    )]
    async fn snapshot_applies_channel_visibility_memory_and_card_containment() {
        use opensecond_core::SpaceId;
        use opensecond_core::agents::{Agent, PrincipalKind};
        use opensecond_core::scope::{AgentMode, ScopeRole, Visibility};
        use opensecond_db::{Database, DatabaseUrl, NewChannel, NewExternal};

        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = at(1_770_000_000_000);
        let clock: Arc<dyn Clock> = Arc::new(opensecond_core::ManualClock::new(now));

        let specialist = Agent {
            id: AgentId::parse("scribe").unwrap(),
            name: "Scribe".to_owned(),
            persona: None,
            principal: "team".to_owned(),
            dm_room_id: Some(RoomId::MAIN),
            project: None,
            spend_cap: None,
            enabled: true,
            worker_shell: false,
            home_space: SpaceId::PERSONAL,
            principal_kind: PrincipalKind::InternalSpecialist,
            reports_to: None,
            budget_limit_cents: None,
            budget_spent_cents: 0,
            visibility_mode: opensecond_core::agents::VisibilityMode::Auto,
            escalation_policy: opensecond_core::agents::EscalationPolicy::OneHop,
            escalation_note: None,
            max_concurrent_threads: opensecond_core::agents::DEFAULT_MAX_CONCURRENT_THREADS,
            role: None,
            notification_mode: opensecond_core::room_notifications::NotificationMode::All,
            avatar: None,
            accent: None,
        };
        let specialist = db
            .agents()
            .create_in_new_room(&specialist, now)
            .await
            .unwrap();

        let public_ch = db
            .scopes()
            .create_channel(
                NewChannel {
                    name: "General".to_owned(),
                    space: SpaceId::PERSONAL,
                    visibility: Visibility::Public,
                    agents: vec![(AgentId::MAIN, AgentMode::Active)],
                    by: None,
                },
                now,
            )
            .await
            .unwrap();
        let private_ch = db
            .scopes()
            .create_channel(
                NewChannel {
                    name: "Private".to_owned(),
                    space: SpaceId::PERSONAL,
                    visibility: Visibility::Private,
                    agents: vec![(specialist.id.clone(), AgentMode::Active)],
                    by: None,
                },
                now,
            )
            .await
            .unwrap();
        let guest_thread = db
            .scopes()
            .create_thread(public_ch.id, "Guest thread", now)
            .await
            .unwrap();
        db.scopes()
            .invite(
                NewExternal {
                    scope: guest_thread.id,
                    address: "guest@example.com".to_owned(),
                    name: Some("Guest".to_owned()),
                    role: ScopeRole::ThreadGuest,
                    invited_by: None,
                },
                now,
            )
            .await
            .unwrap();

        let nodes = crate::services::nodes::NodeService::new(&db, Arc::clone(&clock));
        nodes
            .set_card(RoomId::MAIN, "Main summary", "owner")
            .await
            .unwrap();
        nodes
            .set_card(public_ch.id, "General summary", "owner")
            .await
            .unwrap();
        nodes
            .set_card(guest_thread.id, "Guest thread summary", "owner")
            .await
            .unwrap();

        let facts = crate::services::facts::build_fact_service(
            dir.path().join("facts"),
            Arc::clone(&clock),
            db.events(),
            None,
        );
        let profile = crate::services::profile::build_profile_service(
            facts,
            db.projects(),
            Arc::clone(&clock),
            jiff::tz::TimeZone::UTC,
        );
        let envelope = SessionEnvelope::new(
            db.rooms(),
            None,
            Some(profile),
            Some(nodes),
            Ledger::default(),
            clock,
        );

        let normal = envelope.snapshot(public_ch.id, false).await.unwrap();
        assert!(normal.channels.contains_key(&public_ch.id.get()));
        assert!(!normal.channels.contains_key(&private_ch.id.get()));
        assert!(normal.profile.is_some());
        let normal_cards: Vec<RoomId> = normal.cards.iter().map(|c| c.room).collect();
        assert!(normal_cards.contains(&public_ch.id));
        assert!(normal_cards.contains(&RoomId::MAIN));

        let with_guest = envelope.snapshot(guest_thread.id, false).await.unwrap();
        assert!(with_guest.channels.contains_key(&guest_thread.id.get()));
        assert!(!with_guest.channels.contains_key(&private_ch.id.get()));
        assert!(with_guest.profile.is_none());
        let guest_cards: Vec<RoomId> = with_guest.cards.iter().map(|c| c.room).collect();
        assert_eq!(guest_cards, vec![guest_thread.id]);
    }

    #[test]
    fn boot_body_and_threads_delta_cap_oversized_thread_lists() {
        let mut snap = snapshot();
        for i in 100..220_i64 {
            snap.threads.insert(i, format!("Thread {i}"));
        }
        let boot = boot_body(&snap, None);
        assert!(
            boot.contains(&format!("(and {} more).", 120 - MAX_ACTIVE_THREADS)),
            "{boot}"
        );
        assert_eq!(boot.matches("(thread-").count(), MAX_ACTIVE_THREADS);

        let seen = seen_of(&snap);
        let mut closed = snap;
        closed.threads.clear();
        let d = deltas(&closed, &seen);
        let (_, body) = d
            .iter()
            .find(|(k, _)| *k == DeltaKind::ThreadsChanged)
            .unwrap();
        assert!(
            body.contains("Closed threads:")
                && body.contains(&format!("(and {} more).", 120 - MAX_ACTIVE_THREADS)),
            "{body}"
        );
        assert_eq!(body.matches("(thread-").count(), MAX_ACTIVE_THREADS);
    }

    #[tokio::test]
    async fn snapshot_includes_only_active_task_threads_and_caps_count() {
        use opensecond_core::task::{Status, TaskChange, Who};
        use opensecond_db::{Database, DatabaseUrl, NewTask};

        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let base_ms = 1_770_000_000_000_i64;
        let clock: Arc<dyn Clock> = Arc::new(opensecond_core::ManualClock::new(at(base_ms)));
        let tasks = db.tasks();
        let make_task = |title: String, status: Status, ts_ms: i64| {
            let tasks = tasks.clone();
            async move {
                let ts = at(ts_ms);
                let (task, room) = tasks
                    .create_with_thread(
                        NewTask {
                            title,
                            room: Some(RoomId::MAIN),
                            ..NewTask::default()
                        },
                        Who::Person,
                        ts,
                    )
                    .await
                    .unwrap();
                if status != Status::Todo {
                    tasks
                        .update(
                            task.id,
                            TaskChange {
                                status: Some(status),
                                action: (status == Status::Waiting)
                                    .then(|| Some("Review update".to_owned())),
                                ..TaskChange::default()
                            },
                            Who::Person,
                            None,
                            ts,
                        )
                        .await
                        .unwrap();
                }
                room.unwrap().id.get()
            }
        };

        let mut inactive_rooms = Vec::new();
        for (idx, status) in [Status::Done, Status::Canceled, Status::Todo]
            .into_iter()
            .enumerate()
        {
            let ts = base_ms + i64::try_from(idx).unwrap() * 10;
            inactive_rooms.push(make_task(format!("Inactive {status:?}"), status, ts).await);
        }

        let total_active = MAX_ACTIVE_THREADS + 5;
        let mut active_rooms = Vec::with_capacity(total_active);
        for idx in 0..total_active {
            let status = if idx % 2 == 0 {
                Status::Working
            } else {
                Status::Waiting
            };
            let ts = base_ms + 1_000 + i64::try_from(idx).unwrap() * 10;
            active_rooms.push(make_task(format!("Active {idx}"), status, ts).await);
        }

        let envelope = SessionEnvelope::new(
            db.rooms(),
            None,
            None,
            Some(crate::services::nodes::NodeService::new(
                &db,
                Arc::clone(&clock),
            )),
            Ledger::default(),
            clock,
        )
        .with_tasks(db.tasks());
        let snap = envelope.snapshot(RoomId::MAIN, false).await.unwrap();
        assert_eq!(snap.threads.len(), MAX_ACTIVE_THREADS);
        for inactive in inactive_rooms {
            assert!(!snap.threads.contains_key(&inactive));
        }
        assert!(snap.threads.contains_key(&active_rooms[total_active - 1]));
        assert!(!snap.threads.contains_key(&active_rooms[0]));
    }
}
