//! Sideways node links, distilled node cards, purposeful cross-node reads, session start
//! context assembly, and child-thread roll-ups (ADR 0038 Phase 3).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use opensecond_api as api;
use opensecond_api::chat::{MessageRef, RefKind};
use opensecond_api::node::{
    LinkDirection, NodeCard, NodeCardResponse, NodeLink, NodeLinksResponse, RollupTrigger,
};
use opensecond_core::event::NewEvent;
use opensecond_core::guard::key_mask::mask as mask_secrets;
use opensecond_core::message::{Author, Message, NewMessage, preview};
use opensecond_core::room::Room;
use opensecond_core::task::TaskId;
use opensecond_core::tree::{
    AssembledContext, Budget, CARD_MAX_CHARS, CardEntry, CardRefusal, ContextInput, ContextMessage,
    LinkKind, LinkRefusal, LinkedCardEntry, NodeLink as CoreLink, ReadRefusal, RoomTree,
    validate_card,
};
use opensecond_core::{Clock, MessageId, RoomId};
use opensecond_db::{
    AgentStore, AroundPage, Database, DbError, EventStore, MessageRefStore, MessageStore,
    RoomCardStore, RoomLinkStore, RoomStore, StoredRoomCard, StoredRoomLink,
};

use opensecond_server_foundation::convert::{room_to_api, task_to_api, timestamp_to_api};
use opensecond_server_foundation::family_lookup::{FamilyMembership, NoFamilyMembership};

fn filter_read_page_to_cutoff(page: &mut AroundPage, entry: &opensecond_core::scope::RosterEntry) {
    let before_len = page.messages.len();
    let filtered: Vec<Message> = opensecond_core::group_info::filter_visible_history(
        &page.messages,
        entry.share_past_messages,
        entry.history_cutoff_message_id,
        entry.added_at,
    )
    .into_iter()
    .cloned()
    .collect();
    if filtered.len() < before_len || filtered.is_empty() {
        page.has_earlier = false;
    }
    page.messages = filtered;
}

/// Errors returned by [`NodeService`].
#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    /// Referenced room, thread, link, or message does not exist.
    #[error("not found")]
    NotFound,
    /// Violates a tree, card, link, cycle, isolation, or read permission rule.
    #[error("{0}")]
    Refused(String),
    /// Reading or writing SQLite failed.
    #[error("database error")]
    Database(#[from] DbError),
}

impl From<CardRefusal> for NodeError {
    fn from(value: CardRefusal) -> Self {
        Self::Refused(value.to_string())
    }
}

impl From<LinkRefusal> for NodeError {
    fn from(value: LinkRefusal) -> Self {
        match value {
            LinkRefusal::MissingRoom(_) => Self::NotFound,
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<ReadRefusal> for NodeError {
    fn from(value: ReadRefusal) -> Self {
        match value {
            ReadRefusal::UnknownNode(_) => Self::NotFound,
            ReadRefusal::NotAllowed { .. } | _ => Self::Refused(value.to_string()),
        }
    }
}

/// Output returned by [`NodeService::node_read`].
#[derive(Clone, Debug)]
pub struct NodeReadResult {
    /// Target room details.
    pub target: Room,
    /// Target node's card, if set.
    pub card: Option<StoredRoomCard>,
    /// Target node's sideways links.
    pub links: Vec<NodeLink>,
    /// Requested window of messages from target node, oldest first.
    pub page: AroundPage,
}

/// Coordinates node cards, sideways links, permissioned `node_read`, start/compaction context
/// assembly, and parent/linked roll-ups.
#[derive(Clone, Debug)]
pub struct NodeService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    rooms: RoomStore,
    cards: RoomCardStore,
    links: RoomLinkStore,
    messages: MessageStore,
    events: EventStore,
    refs: MessageRefStore,
    family: Arc<dyn FamilyMembership>,
    agents: AgentStore,
    scopes: crate::scopes::ScopeService,
    clock: Arc<dyn Clock>,
    /// The last roll-up each room posted: an identical one right after it is not posted again.
    last_rollups: Mutex<BTreeMap<RoomId, LastRollup>>,
}

/// A roll-up a bounded thread posted, as [`NodeService::rollup_for_room`] remembers it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LastRollup {
    trigger: RollupTrigger,
    line: String,
}

impl NodeService {
    /// Creates a [`NodeService`] backed by `db` and `clock` with no family-room membership.
    #[must_use]
    pub fn new(db: &Database, clock: Arc<dyn Clock>) -> Self {
        Self::with_family(db, clock, Arc::new(NoFamilyMembership))
    }

    /// Creates a [`NodeService`] backed by `db`, `clock`, and `family` membership lookup.
    #[must_use]
    pub fn with_family(
        db: &Database,
        clock: Arc<dyn Clock>,
        family: Arc<dyn FamilyMembership>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                rooms: db.rooms(),
                cards: db.room_cards(),
                links: db.room_links(),
                messages: db.messages(),
                events: db.events(),
                refs: db.message_refs(),
                family,
                agents: db.agents(),
                scopes: crate::scopes::ScopeService::new(db, Arc::clone(&clock)),
                clock,
                last_rollups: Mutex::new(BTreeMap::new()),
            }),
        }
    }

    fn now(&self) -> jiff::Timestamp {
        self.inner.clock.now()
    }

    async fn ensure_room(&self, room: RoomId) -> Result<Room, NodeError> {
        self.inner.rooms.get(room).await?.ok_or(NodeError::NotFound)
    }

    async fn is_isolated(&self, room: RoomId, tree: &RoomTree) -> Result<bool, DbError> {
        if room == RoomId::MAIN {
            return Ok(false);
        }
        match self.inner.family.person_of(room).await {
            Ok(Some(_)) => return Ok(true),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%room, %error, "family lookup failed; treating room as isolated");
                return Ok(true);
            }
        }
        let tree_root = tree.root_room(room);
        if tree_root != room {
            match self.inner.family.person_of(tree_root).await {
                Ok(Some(_)) => return Ok(true),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(
                        %room,
                        %tree_root,
                        %error,
                        "family lookup failed for root; treating room as isolated"
                    );
                    return Ok(true);
                }
            }
        }
        if self
            .inner
            .agents
            .by_dm_room(room)
            .await?
            .is_some_and(|a| !a.id.is_main())
        {
            return Ok(true);
        }
        if tree_root != room
            && self
                .inner
                .agents
                .by_dm_room(tree_root)
                .await?
                .is_some_and(|a| !a.id.is_main())
        {
            return Ok(true);
        }
        Ok(false)
    }

    /// Reads the distilled summary card for `room`.
    ///
    /// # Errors
    ///
    /// [`NodeError::NotFound`] if `room` does not exist; [`NodeError::Database`] on store error.
    pub async fn card(&self, room: RoomId) -> Result<NodeCardResponse, NodeError> {
        self.ensure_room(room).await?;
        let stored = self.inner.cards.get(room).await?;
        Ok(NodeCardResponse {
            room: room_to_api(room),
            card: stored.map(card_to_api),
        })
    }

    /// Sets or replaces `room`'s node card (masking secrets and validating length), appending a
    /// quiet event note to `room`.
    ///
    /// # Errors
    ///
    /// [`NodeError::NotFound`] if `room` does not exist; [`NodeError::Refused`] if empty or over
    /// [`CARD_MAX_CHARS`]; [`NodeError::Database`] on store error.
    pub async fn set_card(
        &self,
        room: RoomId,
        summary: &str,
        updated_by: &str,
    ) -> Result<NodeCard, NodeError> {
        self.ensure_room(room).await?;
        let masked = mask_secrets(summary, &[], None);
        let validated = validate_card(&masked)?;
        let now = self.now();
        let saved = self
            .inner
            .cards
            .set(room, &validated, updated_by, now)
            .await?;
        self.append_event_note(room, "Node card updated.".to_owned(), now)
            .await;
        Ok(card_to_api(saved))
    }

    /// Lists every sideways link touching `room`.
    ///
    /// # Errors
    ///
    /// [`NodeError::NotFound`] if `room` does not exist; [`NodeError::Database`] on store error.
    pub async fn links(&self, room: RoomId) -> Result<NodeLinksResponse, NodeError> {
        self.ensure_room(room).await?;
        let rows = self.inner.links.touching(room).await?;
        if rows.is_empty() {
            return Ok(NodeLinksResponse {
                room: room_to_api(room),
                links: Vec::new(),
            });
        }
        let needed: Vec<RoomId> = rows
            .iter()
            .flat_map(|link| [link.from, link.to])
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let rooms = self.inner.rooms.get_many(&needed).await?;
        let room_map: BTreeMap<RoomId, Room> = rooms.into_iter().map(|r| (r.id, r)).collect();
        Ok(NodeLinksResponse {
            room: room_to_api(room),
            links: map_links(room, &rows, &room_map),
        })
    }

    /// Creates or updates a sideways link from `from` to `to`.
    ///
    /// Enforces isolation boundaries (no linking across family or configured-agent rooms),
    /// self-link refusal, `depends_on` cycle detection, `relates_to` endpoint canonicalization,
    /// and secret masking on `note`.
    ///
    /// # Errors
    ///
    /// [`NodeError::NotFound`] if either room does not exist; [`NodeError::Refused`] on invariant
    /// violation; [`NodeError::Database`] on store error.
    pub async fn set_link(
        &self,
        from: RoomId,
        to: RoomId,
        kind: api::node::LinkKind,
        note: Option<&str>,
        created_by: &str,
    ) -> Result<NodeLink, NodeError> {
        let Some(core_kind) = LinkKind::parse(kind.as_str()) else {
            return Err(NodeError::Refused(format!(
                "unsupported link kind: {}",
                kind.as_str()
            )));
        };
        let from_room = self.ensure_room(from).await?;
        let to_room = self.ensure_room(to).await?;
        let rooms = self.inner.rooms.list().await?;
        let tree = RoomTree::from_rooms(&rooms);
        if self.is_isolated(from, &tree).await? || self.is_isolated(to, &tree).await? {
            return Err(NodeError::Refused(
                "isolated rooms cannot create or receive sideways links".to_owned(),
            ));
        }
        let existing_rows = self.inner.links.all().await?;
        let existing_core: Vec<CoreLink> = existing_rows.iter().filter_map(to_core_link).collect();
        let masked_note = note.map(|raw| mask_secrets(raw, &[], None));
        let normalized =
            tree.validate_link(from, to, core_kind, masked_note.as_deref(), &existing_core)?;
        let now = self.now();
        let (saved, _created) = self
            .inner
            .links
            .upsert(
                normalized.from,
                normalized.to,
                normalized.kind.as_str(),
                normalized.note.as_deref(),
                created_by,
                now,
            )
            .await?;
        self.append_event_note(
            from,
            format!("Linked {} ({}).", to_room.name, normalized.kind),
            now,
        )
        .await;
        if to != from {
            self.append_event_note(
                to,
                format!("Linked from {} ({}).", from_room.name, normalized.kind),
                now,
            )
            .await;
        }
        let room_map: BTreeMap<RoomId, Room> = rooms.into_iter().map(|r| (r.id, r)).collect();
        Ok(link_to_api(from, &saved, &room_map))
    }

    async fn append_event_note(&self, room: RoomId, text: String, now: jiff::Timestamp) {
        if let Err(error) = self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text,
                    reply_to: None,
                },
                now,
            )
            .await
        {
            tracing::warn!(%room, %error, "node event note append failed");
        }
    }

    /// Deletes link `link_id` if it belongs to `room`.
    ///
    /// # Errors
    ///
    /// [`NodeError::NotFound`] if `room` or `link_id` does not exist or does not touch `room`;
    /// [`NodeError::Database`] on store error.
    pub async fn drop_link_by_id(&self, room: RoomId, link_id: i64) -> Result<(), NodeError> {
        self.ensure_room(room).await?;
        let Some(link) = self.inner.links.get(link_id).await? else {
            return Err(NodeError::NotFound);
        };
        if link.from != room && link.to != room {
            return Err(NodeError::NotFound);
        }
        if !self.inner.links.drop_by_id(link_id).await? {
            return Err(NodeError::NotFound);
        }
        let peer_id = if link.from == room {
            link.to
        } else {
            link.from
        };
        let peer_name = self
            .inner
            .rooms
            .get(peer_id)
            .await?
            .map_or_else(|| format!("Room {peer_id}"), |r| r.name);
        self.append_event_note(
            room,
            format!("Unlinked {peer_name} ({}).", link.kind),
            self.now(),
        )
        .await;
        Ok(())
    }

    /// Drops the sideways link between `from` and `to` of `kind` (`relates_to` canonicalized).
    ///
    /// # Errors
    ///
    /// [`NodeError::NotFound`] if either room does not exist; [`NodeError::Refused`] if the kind
    /// is unknown; [`NodeError::Database`] on store error.
    pub async fn drop_link(
        &self,
        from: RoomId,
        to: RoomId,
        kind: api::node::LinkKind,
    ) -> Result<bool, NodeError> {
        self.ensure_room(from).await?;
        self.ensure_room(to).await?;
        let Some(core_kind) = LinkKind::parse(kind.as_str()) else {
            return Err(NodeError::Refused(format!(
                "unsupported link kind: {}",
                kind.as_str()
            )));
        };
        let (norm_from, norm_to) = if core_kind.is_symmetric() && from > to {
            (to, from)
        } else {
            (from, to)
        };
        Ok(self
            .inner
            .links
            .drop_between(norm_from, norm_to, Some(core_kind.as_str()))
            .await?
            > 0)
    }

    /// Resolves a node reference passed by an MCP tool (`"main"`, numeric room id, task key like
    /// `T-42`, or exact case-insensitive room/thread name).
    ///
    /// # Errors
    ///
    /// [`NodeError::NotFound`] / [`NodeError::Refused`] when blank, ambiguous, or missing;
    /// [`NodeError::Database`] on store error.
    pub async fn resolve_room_ref(&self, reference: &str) -> Result<Room, NodeError> {
        let trimmed = reference.trim();
        if trimmed.is_empty() {
            return Err(NodeError::Refused(
                "target room reference cannot be empty".to_owned(),
            ));
        }
        if trimmed.eq_ignore_ascii_case("main") {
            return self
                .inner
                .rooms
                .get(RoomId::MAIN)
                .await?
                .ok_or(NodeError::NotFound);
        }
        if let Some(rest) = trimmed
            .strip_prefix("thread-")
            .or_else(|| trimmed.strip_prefix("THREAD-"))
            && let Ok(raw_id) = rest.parse::<i64>()
        {
            if raw_id <= 0 {
                return Err(NodeError::Refused(
                    "room id must be a positive number".to_owned(),
                ));
            }
            return self
                .inner
                .rooms
                .get(RoomId::new(raw_id))
                .await?
                .ok_or(NodeError::NotFound);
        }
        if let Ok(raw_id) = trimmed.parse::<i64>() {
            if raw_id <= 0 {
                return Err(NodeError::Refused(
                    "room id must be a positive number".to_owned(),
                ));
            }
            return self
                .inner
                .rooms
                .get(RoomId::new(raw_id))
                .await?
                .ok_or(NodeError::NotFound);
        }
        if let Some(task_id) = opensecond_core::task::search::key_of(trimmed) {
            if let Some(room) = self.inner.rooms.of_task(task_id).await? {
                return Ok(room);
            }
            if let Some(room) = self.inner.rooms.get(RoomId::new(task_id.get())).await?
                && room.parent.is_some()
            {
                return Ok(room);
            }
            return Err(NodeError::NotFound);
        }
        let rooms = self.inner.rooms.list().await?;
        let lower = trimmed.to_lowercase();
        let matches: Vec<Room> = rooms
            .into_iter()
            .filter(|r| r.name.to_lowercase() == lower)
            .collect();
        match matches.as_slice() {
            [] => Err(NodeError::NotFound),
            [only] => Ok(only.clone()),
            _ => Err(NodeError::Refused(format!(
                "multiple nodes are named \"{trimmed}\"; pass its numeric room id or task key"
            ))),
        }
    }

    /// Purposeful read of `target` by `reader` (`node_read` MCP tool).
    ///
    /// Enforces isolation boundaries, tree/link read permission (`may_read`), and cross-room
    /// `around` anchor ownership.
    ///
    /// # Errors
    ///
    /// [`NodeError::NotFound`] if either room or `around` is missing; [`NodeError::Refused`] if
    /// reading is disallowed or `around` belongs to a different room; [`NodeError::Database`] on
    /// store error.
    pub async fn node_read(
        &self,
        reader: RoomId,
        target: RoomId,
        around: Option<MessageId>,
        limit: u64,
    ) -> Result<NodeReadResult, NodeError> {
        self.node_read_for_agent(
            reader,
            &opensecond_core::agents::AgentId::MAIN,
            target,
            around,
            limit,
        )
        .await
    }

    /// Purposeful read of `target` by `actor` running inside `reader`, enforcing cross-Space
    /// Guest isolation (cannot read any node other than `reader`) and per-member
    /// `share_past_messages` history cutoff.
    ///
    /// # Errors
    ///
    /// [`NodeError::NotFound`] if either room or `around` is missing; [`NodeError::Refused`] if
    /// reading is disallowed, `around` belongs to a different room, or `around` predates the
    /// member's join cutoff; [`NodeError::Database`] on store error.
    pub async fn node_read_for_agent(
        &self,
        reader: RoomId,
        actor: &opensecond_core::agents::AgentId,
        target: RoomId,
        around: Option<MessageId>,
        limit: u64,
    ) -> Result<NodeReadResult, NodeError> {
        self.ensure_room(reader).await?;
        let target_room = self.ensure_room(target).await?;
        let scope = self.inner.scopes.readable_scope(reader, actor).await?;
        if scope.is_denied() {
            return Err(NodeError::Refused(
                "membership revoked or access denied for this room".to_owned(),
            ));
        }
        let rooms = self.inner.rooms.list().await?;
        let tree = RoomTree::from_rooms(&rooms);
        if reader != target {
            if scope.is_guest() {
                return Err(NodeError::Refused(
                    "cross-space guests can only read the group channel they were invited to"
                        .to_owned(),
                ));
            }
            if self.is_isolated(reader, &tree).await? || self.is_isolated(target, &tree).await? {
                return Err(NodeError::Refused(
                    "isolated rooms cannot read other nodes".to_owned(),
                ));
            }
        }
        let all_links = self.inner.links.all().await?;
        let core_links: Vec<CoreLink> = all_links.iter().filter_map(to_core_link).collect();
        tree.check_read(reader, target, &core_links)?;
        if reader != target && !self.contains(reader, target).await? {
            return Err(NodeError::Refused(
                "this conversation's audience can't read that one: someone here can't see it"
                    .to_owned(),
            ));
        }
        let member_entry = self
            .check_member_read_boundary(reader, target, actor, around)
            .await?;
        let clamped_limit = limit.clamp(1, 50);
        let mut page = self
            .load_node_read_page(target, around, clamped_limit)
            .await?;
        if let Some(entry) = &member_entry
            && !entry.share_past_messages
        {
            filter_read_page_to_cutoff(&mut page, entry);
        }
        let card = self.inner.cards.get(target).await?;
        let room_map: BTreeMap<RoomId, Room> = rooms.into_iter().map(|r| (r.id, r)).collect();
        let links = map_links(target, &self.inner.links.touching(target).await?, &room_map);
        Ok(NodeReadResult {
            target: target_room,
            card,
            links,
            page,
        })
    }

    async fn check_member_read_boundary(
        &self,
        reader: RoomId,
        target: RoomId,
        actor: &opensecond_core::agents::AgentId,
        around: Option<MessageId>,
    ) -> Result<Option<opensecond_core::scope::RosterEntry>, NodeError> {
        if reader != target {
            return Ok(None);
        }
        let member_entry = self
            .inner
            .scopes
            .roster(reader)
            .await?
            .into_iter()
            .find(|entry| entry.agent == *actor);
        if let Some(entry) = &member_entry
            && !entry.share_past_messages
            && let Some(anchor_id) = around
        {
            match opensecond_core::group_info::effective_history_cutoff(
                entry.share_past_messages,
                entry.history_cutoff_message_id,
                entry.added_at,
            ) {
                Some(opensecond_core::memory::recall::HistoryCutoff::AfterMessage(cutoff))
                    if anchor_id <= cutoff =>
                {
                    return Err(NodeError::Refused(
                        "message predates member join cutoff".to_owned(),
                    ));
                }
                Some(opensecond_core::memory::recall::HistoryCutoff::AtOrAfterTimestamp(ts)) => {
                    let Some(anchor) = self.inner.messages.get(anchor_id).await? else {
                        return Err(NodeError::NotFound);
                    };
                    if anchor.created_at < ts {
                        return Err(NodeError::Refused(
                            "message predates member join cutoff".to_owned(),
                        ));
                    }
                }
                _ => {}
            }
        }
        Ok(member_entry)
    }

    async fn load_node_read_page(
        &self,
        target: RoomId,
        around: Option<MessageId>,
        clamped_limit: u64,
    ) -> Result<AroundPage, NodeError> {
        match around {
            Some(anchor_id) => {
                let Some(anchor) = self.inner.messages.get(anchor_id).await? else {
                    return Err(NodeError::NotFound);
                };
                if anchor.room != target {
                    return Err(NodeError::Refused(format!(
                        "message {} does not belong to room {}",
                        anchor_id.get(),
                        target.get()
                    )));
                }
                Ok(self
                    .inner
                    .messages
                    .around(target, anchor_id, clamped_limit)
                    .await?)
            }
            None => Ok(self
                .inner
                .messages
                .latest_page(target, clamped_limit)
                .await?),
        }
    }

    /// Assembles start-of-session or post-compaction context for `room` within `budget`.
    ///
    /// Isolated rooms (family / configured agent rooms) only ever see their own card and own
    /// recent messages — never parent, Main, or linked nodes.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading SQLite fails.
    pub async fn assemble_start_context(
        &self,
        room: RoomId,
        budget: Budget,
    ) -> Result<AssembledContext, DbError> {
        self.assemble_start_context_for_agent(room, &opensecond_core::agents::AgentId::MAIN, budget)
            .await
    }

    /// Assembles start/compaction context specifically for `actor` in `room`, enforcing guest
    /// isolation and per-member `share_past_messages` history cutoff.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading SQLite fails.
    pub async fn assemble_start_context_for_agent(
        &self,
        room: RoomId,
        actor: &opensecond_core::agents::AgentId,
        budget: Budget,
    ) -> Result<AssembledContext, DbError> {
        Ok(self
            .start_context_input_for_agent(room, actor, budget)
            .await?
            .map_or_default(|input| opensecond_core::tree::assemble_context(&input, &budget)))
    }

    /// Builds one [`opensecond_core::scope::Audience`] snapshot for reuse across multiple
    /// containment and visibility checks in the same operation.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn audience(&self) -> Result<Option<opensecond_core::scope::Audience>, DbError> {
        Ok(self.inner.scopes.snapshot().await?.audience())
    }

    /// What [`Self::assemble_start_context`] assembles for `room` within `budget`, before it is
    /// written out: its cards one by one (each with when it changed), the anchor chain and the
    /// recents; none when `room` is not known. The same isolation applies.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading SQLite fails.
    pub async fn start_context_input(
        &self,
        room: RoomId,
        budget: Budget,
    ) -> Result<Option<ContextInput>, DbError> {
        self.start_context_input_for_agent(room, &opensecond_core::agents::AgentId::MAIN, budget)
            .await
    }

    /// Builds [`ContextInput`] for `actor` in `room`, enforcing guest isolation and
    /// `share_past_messages` history cutoff.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading SQLite fails.
    pub async fn start_context_input_for_agent(
        &self,
        room: RoomId,
        actor: &opensecond_core::agents::AgentId,
        budget: Budget,
    ) -> Result<Option<ContextInput>, DbError> {
        self.start_context_input_inner(room, actor, budget, AudienceMode::Load)
            .await
    }

    /// Like [`Self::start_context_input_for_agent`], reusing a pre-built `audience` snapshot.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading SQLite fails.
    pub async fn start_context_input_for_agent_with_audience(
        &self,
        room: RoomId,
        actor: &opensecond_core::agents::AgentId,
        budget: Budget,
        audience: Option<&opensecond_core::scope::Audience>,
    ) -> Result<Option<ContextInput>, DbError> {
        self.start_context_input_inner(room, actor, budget, AudienceMode::Reuse(audience))
            .await
    }

    async fn start_context_input_inner(
        &self,
        room: RoomId,
        actor: &opensecond_core::agents::AgentId,
        budget: Budget,
        audience_mode: AudienceMode<'_>,
    ) -> Result<Option<ContextInput>, DbError> {
        let Some(current) = self.inner.rooms.get(room).await? else {
            return Ok(None);
        };
        let rooms = self.inner.rooms.list().await?;
        let tree = RoomTree::from_rooms(&rooms);
        let recent_page = self
            .inner
            .messages
            .latest_page(room, u64::try_from(budget.max_recents).unwrap_or(20))
            .await?;
        let entry = self
            .inner
            .scopes
            .roster(room)
            .await?
            .into_iter()
            .find(|e| e.agent == *actor);
        let filtered_messages: Vec<&Message> = match &entry {
            Some(e) => opensecond_core::group_info::filter_visible_history(
                &recent_page.messages,
                e.share_past_messages,
                e.history_cutoff_message_id,
                e.added_at,
            ),
            None => recent_page.messages.iter().collect(),
        };
        let recent_messages: Vec<ContextMessage> = filtered_messages
            .into_iter()
            .filter(|m| !m.text.trim().is_empty())
            .map(message_to_context)
            .collect();

        let is_guest = match audience_mode {
            AudienceMode::Reuse(Some(audience)) => audience.is_guest_in(room, actor),
            AudienceMode::Reuse(None) | AudienceMode::Load => {
                entry.as_ref().is_some_and(|e| e.role.is_guest())
                    || self.inner.scopes.agent_is_guest_in(room, actor).await?
            }
        };
        if is_guest || self.is_isolated(room, &tree).await? {
            let own_card = self
                .inner
                .cards
                .get(room)
                .await?
                .map(|c| card_entry(&current, &c));
            return Ok(Some(ContextInput {
                own_card,
                recent_messages,
                ..ContextInput::default()
            }));
        }

        self.connected_context_input(
            &current,
            &rooms,
            &tree,
            recent_messages,
            budget,
            audience_mode,
        )
        .await
        .map(Some)
    }

    async fn connected_context_input(
        &self,
        current: &Room,
        rooms: &[Room],
        tree: &RoomTree,
        recent_messages: Vec<ContextMessage>,
        budget: Budget,
        audience_mode: AudienceMode<'_>,
    ) -> Result<ContextInput, DbError> {
        let room = current.id;
        let room_map: BTreeMap<RoomId, Room> = rooms.iter().cloned().map(|r| (r.id, r)).collect();
        let touching = self.inner.links.touching(room).await?;
        let parent_id = tree.parent_of(room);

        let mut needed_ids = BTreeSet::from([room, RoomId::MAIN]);
        if let Some(pid) = parent_id {
            needed_ids.insert(pid);
        }
        let mut isolated_peers = BTreeSet::new();
        for link in &touching {
            let peer = if link.from == room {
                link.to
            } else {
                link.from
            };
            if self.is_isolated(peer, tree).await? {
                isolated_peers.insert(peer);
            } else {
                needed_ids.insert(peer);
            }
        }
        let ids_vec: Vec<RoomId> = needed_ids.into_iter().collect();
        let cards_map: BTreeMap<RoomId, StoredRoomCard> = self.inner.cards.many(&ids_vec).await?;

        let own_card = cards_map.get(&room).map(|c| card_entry(current, c));
        let parent_card = parent_id.and_then(|pid| {
            let r = room_map.get(&pid)?;
            cards_map.get(&pid).map(|c| card_entry(r, c))
        });
        let main_card = room_map
            .get(&RoomId::MAIN)
            .and_then(|r| cards_map.get(&RoomId::MAIN).map(|c| card_entry(r, c)));
        let linked_cards =
            build_linked_entries(room, &touching, &isolated_peers, &room_map, &cards_map);
        let anchor_chain = self
            .anchor_reply_chain(current, budget.max_anchor_chain)
            .await?;

        let mut input = ContextInput {
            own_card,
            parent_card,
            main_card,
            anchor_chain,
            linked_cards,
            recent_messages,
        };
        match audience_mode {
            AudienceMode::Reuse(audience) => apply_containment(room, &mut input, audience),
            AudienceMode::Load => self.contain(room, &mut input).await?,
        }
        Ok(input)
    }

    /// Audience containment (ADR 0045 Section 3): leaves out of `room`'s context every Card
    /// whose Scope someone who can view `room` can't view. A Scope with a guest keeps its own
    /// Card, its anchor message and its own messages only. Without an audience (it could not
    /// be built), everything but its own is left out.
    async fn contain(&self, room: RoomId, input: &mut ContextInput) -> Result<(), DbError> {
        let snapshot = self.inner.scopes.snapshot().await?;
        let audience = snapshot.audience();
        apply_containment(room, input, audience.as_ref());
        Ok(())
    }

    /// The memory a session of `agent` in `room` may recall from (ADR 0045 Section 3): its
    /// own, the Scope's and its contained ancestors', and the Space's when nobody outside it
    /// can view the Scope. Without an audience, only the Agent's own and the Scope's.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn memory_partitions(
        &self,
        room: RoomId,
        agent: &opensecond_core::agents::AgentId,
    ) -> Result<Vec<opensecond_core::scope::MemoryPartition>, DbError> {
        use opensecond_core::scope::MemoryPartition;

        Ok(match self.inner.scopes.snapshot().await?.audience() {
            Some(audience) => audience.agent_memory_partitions(room, agent),
            None => vec![
                MemoryPartition::Agent(agent.clone()),
                MemoryPartition::Scope(room),
            ],
        })
    }

    /// The Channels `agent` can view (a `🔒` one it isn't in is left out); none when the
    /// audience can't be built.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn visible_to(
        &self,
        agent: &opensecond_core::agents::AgentId,
    ) -> Result<Option<BTreeSet<RoomId>>, DbError> {
        let Ok(subject) = opensecond_core::scope::agent_scope_subject(agent) else {
            return Ok(None);
        };
        Ok(self
            .inner
            .scopes
            .snapshot()
            .await?
            .audience()
            .map(|audience| audience.visible_to(&subject).into_iter().collect()))
    }

    /// Whether `source`'s content may go into a session in `reader` (audience containment).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn contains(&self, reader: RoomId, source: RoomId) -> Result<bool, DbError> {
        if reader == source {
            return Ok(true);
        }
        Ok(self
            .inner
            .scopes
            .snapshot()
            .await?
            .audience()
            .is_some_and(|audience| audience.contains(reader, source)))
    }

    async fn anchor_reply_chain(
        &self,
        current: &Room,
        max_len: usize,
    ) -> Result<Vec<ContextMessage>, DbError> {
        let (Some(mut cursor), Some(parent_id)) = (current.anchor, current.parent) else {
            return Ok(Vec::new());
        };
        let mut chain = Vec::new();
        let mut seen = BTreeSet::new();
        while chain.len() < max_len && seen.insert(cursor) {
            let Some(msg) = self.inner.messages.get(cursor).await? else {
                break;
            };
            if msg.room != parent_id {
                break;
            }
            chain.push(message_to_context(&msg));
            let Some(next) = msg.reply_to else {
                break;
            };
            cursor = next;
        }
        chain.reverse();
        Ok(chain)
    }

    async fn ensure_fallback_card(
        &self,
        thread_room: RoomId,
        room_name: &str,
        trigger: &RollupTrigger,
        summary_hint: &str,
        now: jiff::Timestamp,
    ) -> Result<Option<StoredRoomCard>, DbError> {
        let card = self.inner.cards.get(thread_room).await?;
        let needs_fallback = matches!(
            trigger,
            RollupTrigger::Done | RollupTrigger::Blocked | RollupTrigger::Ask
        );
        if card.is_some() || !needs_fallback {
            return Ok(card);
        }
        let raw = [summary_hint.trim(), room_name.trim()]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or("Completed");
        let masked = mask_secrets(raw, &[], None);
        let clipped: String = masked.trim().chars().take(CARD_MAX_CHARS).collect();
        if clipped.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            self.inner
                .cards
                .set(thread_room, &clipped, "system", now)
                .await?,
        ))
    }

    /// Posts a visible roll-up message (with `thread` chip) into `thread_room_id`'s parent room
    /// and enqueues `"rollup"` (for parent) and `"link"` (for `depends_on` waiters / `informs`
    /// targets) wake events.
    ///
    /// Guarantees a fallback card is written if a thread finishes, blocks, or asks without a card.
    /// Does nothing if `thread_room_id` does not exist, nor when the room's last roll-up was this
    /// same one (same trigger, same line): it is not posted twice in a row.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading/writing SQLite fails.
    pub async fn rollup_for_room(
        &self,
        thread_room_id: RoomId,
        trigger: RollupTrigger,
        summary_hint: &str,
    ) -> Result<(), DbError> {
        let Some(thread_room) = self.inner.rooms.get(thread_room_id).await? else {
            return Ok(());
        };
        let now = self.now();
        let card = self
            .ensure_fallback_card(
                thread_room.id,
                &thread_room.name,
                &trigger,
                summary_hint,
                now,
            )
            .await?;

        let rooms = self.inner.rooms.list().await?;
        let tree = RoomTree::from_rooms(&rooms);
        let all_links = self.inner.links.all().await?;
        let core_links: Vec<CoreLink> = all_links.iter().filter_map(to_core_link).collect();
        let targets = tree.rollup_targets(thread_room.id, &core_links);

        let body_text = rollup_body_text(&trigger, summary_hint, card.as_ref(), &thread_room.name);
        let verb = rollup_verb(&trigger);
        let parent_line = mask_secrets(
            &format!("Thread \"{}\" {}: {}", thread_room.name, verb, body_text),
            &[],
            None,
        );

        let rollup = LastRollup {
            trigger: trigger.clone(),
            line: parent_line.clone(),
        };
        if !self.claim_rollup(thread_room.id, &rollup) {
            tracing::debug!(
                room = thread_room.id.get(),
                trigger = trigger.as_str(),
                "same roll-up as the room's last: not posted again"
            );
            return Ok(());
        }
        let delivered = async {
            if let Some(parent_id) = targets.parent {
                self.post_rollup_message(parent_id, &parent_line, &thread_room, &trigger, now)
                    .await?;
                self.inner
                    .events
                    .add(NewEvent::new(parent_id, "rollup", parent_line.clone()), now)
                    .await?;
            }

            for recipient in targets.informs_recipients {
                if self.is_isolated(recipient, &tree).await? {
                    continue;
                }
                self.post_rollup_message(recipient, &parent_line, &thread_room, &trigger, now)
                    .await?;
            }

            let concise = preview(&one_line(&body_text), 220);
            let link_text = format!(
                "From thread \"{}\" ({verb}, thread-{}): {concise}",
                thread_room.name,
                thread_room.id.get()
            );
            for recipient in targets.link_recipients {
                if self.is_isolated(recipient, &tree).await? {
                    continue;
                }
                self.inner
                    .events
                    .add(NewEvent::new(recipient, "link", link_text.clone()), now)
                    .await?;
            }
            Ok(())
        }
        .await;
        if delivered.is_err() {
            self.release_rollup(thread_room.id, &rollup);
        }
        delivered
    }

    /// Posts a visible roll-up for `task_id`'s live thread room via [`Self::rollup_for_room`].
    ///
    /// Does nothing for tasks that have no live thread room.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading/writing SQLite fails.
    pub async fn rollup_for_task(
        &self,
        task_id: TaskId,
        trigger: RollupTrigger,
        summary_hint: &str,
    ) -> Result<(), DbError> {
        let Some(thread_room) = self.inner.rooms.live_thread_of(task_id).await? else {
            return Ok(());
        };
        self.rollup_for_room(thread_room.id, trigger, summary_hint)
            .await
    }

    /// Notes `rollup` as the room's last one, unless it already was: then it is a repeat.
    fn claim_rollup(&self, room: RoomId, rollup: &LastRollup) -> bool {
        let mut last = self
            .inner
            .last_rollups
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if last.get(&room) == Some(rollup) {
            return false;
        }
        last.insert(room, rollup.clone());
        true
    }

    /// Forgets `rollup` as the room's last one (it failed to post), so it may be tried again.
    fn release_rollup(&self, room: RoomId, rollup: &LastRollup) {
        let mut last = self
            .inner
            .last_rollups
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if last.get(&room) == Some(rollup) {
            last.remove(&room);
        }
    }

    async fn post_rollup_message(
        &self,
        recipient: RoomId,
        line: &str,
        thread_room: &Room,
        trigger: &RollupTrigger,
        now: jiff::Timestamp,
    ) -> Result<(), DbError> {
        let posted = self
            .inner
            .messages
            .append(
                NewMessage {
                    room: recipient,
                    author: Author::Event,
                    text: line.to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await?;
        let chip = MessageRef {
            kind: RefKind::Thread,
            label: thread_room.name.clone(),
            task: thread_room.task.map(task_to_api),
            title: Some(thread_room.name.clone()),
            url: None,
            name: None,
            room: Some(room_to_api(thread_room.id)),
            trigger: Some(trigger.clone()),
        };
        crate::refs::keep_refs(&self.inner.refs, posted.id, &[chip]).await?;
        Ok(())
    }
}

fn rollup_verb(trigger: &RollupTrigger) -> &str {
    match trigger {
        RollupTrigger::Done => "finished",
        RollupTrigger::Blocked => "is blocked",
        RollupTrigger::Ask => "needs your decision",
        RollupTrigger::PlanStep => "updated",
        RollupTrigger::Other(other) => other.as_str(),
        _ => trigger.as_str(),
    }
}

fn rollup_body_text(
    trigger: &RollupTrigger,
    summary_hint: &str,
    card: Option<&StoredRoomCard>,
    fallback_title: &str,
) -> String {
    let card_text = card.map(|c| c.body.trim()).filter(|s| !s.is_empty());
    let hint_masked = mask_secrets(summary_hint.trim(), &[], None);
    let hint = hint_masked.trim();
    match trigger {
        RollupTrigger::Done => card_text
            .or_else(|| (!hint.is_empty()).then_some(hint))
            .unwrap_or(fallback_title)
            .to_owned(),
        RollupTrigger::Ask | RollupTrigger::Blocked | RollupTrigger::PlanStep | _ => {
            if hint.is_empty() {
                card_text.unwrap_or(fallback_title).to_owned()
            } else {
                hint.to_owned()
            }
        }
    }
}

fn build_linked_entries(
    room: RoomId,
    touching: &[StoredRoomLink],
    isolated_peers: &BTreeSet<RoomId>,
    room_map: &BTreeMap<RoomId, Room>,
    cards_map: &BTreeMap<RoomId, StoredRoomCard>,
) -> Vec<LinkedCardEntry> {
    let mut out = Vec::new();
    for link in touching {
        let peer = if link.from == room {
            link.to
        } else {
            link.from
        };
        if isolated_peers.contains(&peer) {
            continue;
        }
        let Some(kind) = LinkKind::parse(&link.kind) else {
            continue;
        };
        let Some(peer_room) = room_map.get(&peer) else {
            continue;
        };
        let Some(peer_card) = cards_map.get(&peer) else {
            continue;
        };
        out.push(LinkedCardEntry {
            card: card_entry(peer_room, peer_card),
            kind,
            note: link.note.clone(),
        });
    }
    out
}

fn card_to_api(stored: StoredRoomCard) -> NodeCard {
    NodeCard {
        room: room_to_api(stored.room),
        summary: stored.body,
        updated_at: timestamp_to_api(stored.updated_at),
    }
}

fn to_core_link(stored: &StoredRoomLink) -> Option<CoreLink> {
    Some(CoreLink {
        from: stored.from,
        to: stored.to,
        kind: LinkKind::parse(&stored.kind)?,
        note: stored.note.clone(),
        updated_at: stored.created_at,
    })
}

fn map_links(
    room: RoomId,
    rows: &[StoredRoomLink],
    rooms: &BTreeMap<RoomId, Room>,
) -> Vec<NodeLink> {
    let mut mapped: Vec<NodeLink> = rows
        .iter()
        .map(|row| link_to_api(room, row, rooms))
        .collect();
    mapped.sort_by(|a, b| {
        link_priority(&a.kind)
            .cmp(&link_priority(&b.kind))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    mapped
}

fn link_priority(kind: &api::node::LinkKind) -> u8 {
    match kind {
        api::node::LinkKind::DependsOn => 0,
        api::node::LinkKind::Informs => 1,
        api::node::LinkKind::RelatesTo => 2,
        _ => 3,
    }
}

fn link_to_api(viewer: RoomId, row: &StoredRoomLink, rooms: &BTreeMap<RoomId, Room>) -> NodeLink {
    let kind = api::node::LinkKind::from(row.kind.as_str());
    let (peer, direction) = if kind == api::node::LinkKind::RelatesTo {
        let peer = if row.from == viewer { row.to } else { row.from };
        (peer, LinkDirection::Mutual)
    } else if row.from == viewer {
        (row.to, LinkDirection::Outgoing)
    } else {
        (row.from, LinkDirection::Incoming)
    };
    let peer_room = rooms.get(&peer);
    let peer_name = peer_room.map_or_else(|| format!("Room {peer}"), |r| r.name.clone());
    let peer_task = peer_room.and_then(|r| r.task).map(task_to_api);
    NodeLink {
        id: row.id,
        from: room_to_api(row.from),
        to: room_to_api(row.to),
        peer: room_to_api(peer),
        peer_name,
        peer_task,
        kind,
        direction,
        note: row.note.clone(),
        created_at: timestamp_to_api(row.created_at),
        updated_at: timestamp_to_api(row.created_at),
    }
}

fn card_entry(room: &Room, stored: &StoredRoomCard) -> CardEntry {
    CardEntry {
        room: room.id,
        name: room.name.clone(),
        summary: stored.body.clone(),
        updated_at: stored.updated_at,
    }
}

fn message_to_context(msg: &Message) -> ContextMessage {
    let author = match msg.author {
        Author::User => "Owner",
        Author::Assistant => "Assistant",
        Author::Event => "Event",
    };
    ContextMessage {
        author: author.to_owned(),
        text: one_line(&msg.text),
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

enum AudienceMode<'a> {
    Load,
    Reuse(Option<&'a opensecond_core::scope::Audience>),
}

fn apply_containment(
    room: RoomId,
    input: &mut ContextInput,
    audience: Option<&opensecond_core::scope::Audience>,
) {
    let Some(audience) = audience else {
        input.parent_card = None;
        input.main_card = None;
        input.linked_cards.clear();
        input.anchor_chain.clear();
        return;
    };
    let keep = |card: &Option<CardEntry>| {
        card.as_ref()
            .is_some_and(|c| audience.contains(room, c.room))
    };
    if !keep(&input.parent_card) {
        input.parent_card = None;
    }
    if !keep(&input.main_card) {
        input.main_card = None;
    }
    input
        .linked_cards
        .retain(|linked| audience.contains(room, linked.card.room));
    if audience.has_guests(room) {
        let anchor = input.anchor_chain.pop();
        input.anchor_chain = anchor.into_iter().collect();
    }
}
