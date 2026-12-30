//! Scopes as the server sees them (ADR 0045): every room with its Space, visibility and
//! lifetime, its effective roster of Agents, its external connections, and the [`Audience`]
//! built from them for audience containment.
//!
//! A room whose roster was never written has its **own Agent** as its one `active` member: the
//! configured Agent whose room it is, or, for a bounded Scope, the own Agent of its nearest
//! Channel; the default Agent for every other room. So a server that never touched a roster
//! behaves as it did with one assistant per room.

use std::collections::{BTreeMap, BTreeSet};

use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::rebac::SpaceAccess;
use opensecond_core::scope::{
    AgentMode, Audience, ExternalConnection, LanePolicy, Participant, RosterEntry, ScopeLifetime,
    ScopeMeta, ScopeNode, ScopeRole, owner_subject,
};
use opensecond_core::space::SpaceKind;
use opensecond_core::{Clock, RoomId, SpaceId};
use opensecond_db::{AgentStore, Database, DbError, ScopeStore, ScopeStoreError, SpaceStore};

/// Every Scope with its effective roster and external connections, read at one time.
#[derive(Clone, Debug, Default)]
pub struct ScopeSnapshot {
    /// Every room as a Scope.
    pub metas: BTreeMap<RoomId, ScopeMeta>,
    /// The rosters that were written.
    pub stored: BTreeMap<RoomId, Vec<RosterEntry>>,
    /// The standing external connections.
    pub external: Vec<ExternalConnection>,
    /// Each configured Agent's private `direct` DM room (decoupled from work ownership).
    pub dm_agents: BTreeMap<RoomId, AgentId>,
    /// Every configured Agent keyed by id.
    pub agents: BTreeMap<AgentId, Agent>,
    /// When it was read (rosters made up for rooms without one are added at this time).
    pub at: Option<jiff::Timestamp>,
}

impl ScopeSnapshot {
    /// The nearest top-level container (`ongoing` Channel or `direct` DM) of `room`: itself when
    /// top-level, else its nearest top-level ancestor (Main when the chain is broken).
    #[must_use]
    pub fn top_container(&self, room: RoomId) -> RoomId {
        let mut current = room;
        for _ in 0..=opensecond_core::tree::MAX_TREE_DEPTH {
            match self.metas.get(&current) {
                Some(meta) if meta.is_top_level() => return current,
                Some(ScopeMeta {
                    parent: Some(parent),
                    ..
                }) => current = *parent,
                _ => break,
            }
        }
        RoomId::MAIN
    }

    /// The Agent whose `direct` DM room is `room`'s top container, if any.
    #[must_use]
    pub fn dm_agent(&self, room: RoomId) -> Option<AgentId> {
        self.dm_agents.get(&self.top_container(room)).cloned()
    }

    /// The room's designated lead Agent when set, enabled, and present on its effective roster.
    #[must_use]
    pub fn lead_agent(&self, room: RoomId) -> Option<AgentId> {
        let lead = self.metas.get(&room)?.lead_agent_id.as_ref()?;
        let enabled = lead.is_main() || self.agents.get(lead).is_some_and(|a| a.enabled);
        if !enabled {
            return None;
        }
        self.roster(room)
            .iter()
            .any(|entry| entry.agent == *lead)
            .then(|| lead.clone())
    }

    /// The primary Agent answering `room`'s own turn pipeline: the `direct` DM owner if any,
    /// otherwise the room's enabled designated lead on its roster.
    #[must_use]
    pub fn primary_agent(&self, room: RoomId) -> Option<AgentId> {
        self.dm_agent(room).or_else(|| self.lead_agent(room))
    }

    /// `room`'s roster: the one written; for a bounded Scope, inherits its parent container's
    /// stored members (per-channel); else the DM's Agent when rooted in a `direct` DM, or `main`
    /// only within the Personal Space.
    #[must_use]
    pub fn roster(&self, room: RoomId) -> Vec<RosterEntry> {
        if let Some(stored) = self.stored.get(&room)
            && !stored.is_empty()
        {
            return stored.clone();
        }
        let meta = self.metas.get(&room);
        if meta.is_some_and(|m| m.lifetime == ScopeLifetime::Bounded) {
            let parent = self.top_container(room);
            if parent != room
                && let Some(parent_entries) = self.stored.get(&parent)
                && !parent_entries.is_empty()
            {
                return parent_entries
                    .iter()
                    .filter(|entry| entry.role == ScopeRole::Member)
                    .map(|entry| RosterEntry {
                        lane_policy: LanePolicy::PerChannel,
                        ..entry.clone()
                    })
                    .collect();
            }
        }
        let at = self.at.unwrap_or(jiff::Timestamp::UNIX_EPOCH);
        if let Some(dm) = self.dm_agents.get(&self.top_container(room)) {
            return vec![RosterEntry {
                agent: dm.clone(),
                mode: AgentMode::Active,
                lane_policy: LanePolicy::PerChannel,
                role: ScopeRole::Member,
                share_past_messages: true,
                history_cutoff_message_id: None,
                added_by: None,
                added_at: at,
            }];
        }
        if meta.is_none_or(|m| m.space == SpaceId::PERSONAL) {
            return vec![RosterEntry {
                agent: AgentId::MAIN,
                mode: AgentMode::Active,
                lane_policy: LanePolicy::PerChannel,
                role: ScopeRole::Member,
                share_past_messages: true,
                history_cutoff_message_id: None,
                added_by: None,
                added_at: at,
            }];
        }
        Vec::new()
    }

    /// Whether `room`'s effective roster currently includes any cross-Space or bounded-thread
    /// Guest.
    #[must_use]
    pub fn room_has_guests(&self, room: RoomId) -> bool {
        self.roster(room).iter().any(|e| e.role.is_guest())
    }

    /// Whether `agent` participates in `room` strictly as a guest (`thread_guest` or
    /// `channel_guest`).
    #[must_use]
    pub fn agent_is_guest_in(&self, room: RoomId, agent: &AgentId) -> bool {
        self.roster(room)
            .iter()
            .any(|e| e.agent == *agent && e.role.is_guest())
    }

    /// Computes `actor`'s membership classification in `room` without issuing any DB query.
    #[must_use]
    pub fn actor_room_membership(
        &self,
        room: RoomId,
        actor: &AgentId,
    ) -> opensecond_core::memory::recall::ActorRoomMembership {
        use opensecond_core::memory::recall::ActorRoomMembership;

        let Some(meta) = self.metas.get(&room) else {
            return ActorRoomMembership::NotMember;
        };
        let roster = self.roster(room);
        if let Some(entry) = roster.into_iter().find(|e| e.agent == *actor) {
            return if entry.role.is_guest() {
                ActorRoomMembership::Guest {
                    agent_id: actor.clone(),
                    room,
                    share_past_messages: entry.share_past_messages,
                    history_cutoff_message_id: entry.history_cutoff_message_id,
                    joined_at: entry.added_at,
                }
            } else {
                ActorRoomMembership::Member {
                    agent_id: actor.clone(),
                    room,
                    room_space: meta.space,
                    share_past_messages: entry.share_past_messages,
                    history_cutoff_message_id: entry.history_cutoff_message_id,
                    joined_at: entry.added_at,
                }
            };
        }
        if actor.is_main()
            && self.stored.get(&room).is_none_or(Vec::is_empty)
            && self.dm_agent(room).is_none()
        {
            return ActorRoomMembership::OwnerSpace { space: meta.space };
        }
        ActorRoomMembership::NotMember
    }

    /// Computes the fail-closed [`ReadableScope`](opensecond_core::memory::recall::ReadableScope)
    /// for `actor` in `room` without issuing any DB query.
    #[must_use]
    pub fn readable_scope(
        &self,
        room: RoomId,
        actor: &AgentId,
    ) -> opensecond_core::memory::recall::ReadableScope {
        opensecond_core::memory::recall::compute_readable_scope(
            &self.actor_room_membership(room, actor),
        )
    }

    /// Whether `agent` in `room` may access host-Space memory (fail-closed if audience cannot be
    /// built).
    #[must_use]
    pub fn agent_space_memory_allowed(&self, room: RoomId, agent: &AgentId) -> bool {
        self.audience()
            .is_some_and(|audience| audience.agent_can_access_space_memory(room, agent))
    }

    /// The external connections of `room`.
    pub fn external_of(&self, room: RoomId) -> impl Iterator<Item = &ExternalConnection> {
        self.external.iter().filter(move |c| c.scope == room)
    }

    /// Who can view what, with `opensecond-rebac`; none (and a warning) when it can't be built.
    #[must_use]
    pub fn audience(&self) -> Option<Audience> {
        let nodes = self.metas.values().map(|meta| ScopeNode {
            meta: meta.clone(),
            participants: self
                .roster(meta.room)
                .into_iter()
                .map(|entry| Participant::Agent(entry.agent, entry.role))
                .chain(
                    self.external_of(meta.room)
                        .map(|c| Participant::External(c.id, c.role)),
                )
                .collect(),
        });
        // The owner is the one person in every Space for now.
        let owner = owner_subject().ok()?;
        let spaces: BTreeSet<SpaceId> = self.metas.values().map(|m| m.space).collect();
        let members: Vec<(SpaceId, _)> = spaces
            .into_iter()
            .map(|space| (space, owner.clone()))
            .collect();
        // Skip disabled agents and corrupt personal-space external principals so one orphaned row
        // cannot break Audience construction for the entire workspace.
        let valid_agents = self.agents.values().filter(|agent| {
            if !agent.enabled {
                tracing::debug!(agent = %agent.id, "skipping disabled agent in Scope audience");
                return false;
            }
            if agent.principal_kind
                == opensecond_core::agents::AgentPrincipalKind::ExternalPrincipal
                && agent.home_space == SpaceId::PERSONAL
            {
                tracing::debug!(
                    agent = %agent.id,
                    "skipping invalid external_principal agent bound to Personal Space"
                );
                return false;
            }
            true
        });
        match Audience::build_with_agents(nodes, members, valid_agents) {
            Ok(audience) => Some(audience),
            Err(error) => {
                tracing::warn!(%error, "the Scopes' audience could not be built");
                None
            }
        }
    }
}

/// Reads Scopes and their rosters.
#[derive(Clone, Debug)]
pub struct ScopeService {
    scopes: ScopeStore,
    agents: AgentStore,
    spaces: SpaceStore,
    clock: std::sync::Arc<dyn Clock>,
}

impl ScopeService {
    /// A service over `db`.
    #[must_use]
    pub fn new(db: &Database, clock: std::sync::Arc<dyn Clock>) -> Self {
        Self {
            scopes: db.scopes(),
            agents: db.agents(),
            spaces: db.spaces(),
            clock,
        }
    }

    /// The store.
    #[must_use]
    pub fn store(&self) -> &ScopeStore {
        &self.scopes
    }

    /// The Space store.
    #[must_use]
    pub fn spaces(&self) -> &SpaceStore {
        &self.spaces
    }

    /// Every Space's display name keyed by [`SpaceId`].
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn space_names(&self) -> Result<BTreeMap<SpaceId, String>, DbError> {
        Ok(self
            .spaces
            .list()
            .await?
            .into_iter()
            .map(|s| (s.id, s.name))
            .collect())
    }

    /// Returns the fail-closed [`ActorRoomMembership`](opensecond_core::memory::recall::ActorRoomMembership)
    /// for `actor` in `room`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn actor_room_membership(
        &self,
        room: RoomId,
        actor: &AgentId,
    ) -> Result<opensecond_core::memory::recall::ActorRoomMembership, DbError> {
        Ok(self.snapshot().await?.actor_room_membership(room, actor))
    }

    /// Computes the mandatory fail-closed [`ReadableScope`](opensecond_core::memory::recall::ReadableScope)
    /// for `actor` in `room`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn readable_scope(
        &self,
        room: RoomId,
        actor: &AgentId,
    ) -> Result<opensecond_core::memory::recall::ReadableScope, DbError> {
        Ok(self.snapshot().await?.readable_scope(room, actor))
    }

    /// Whether `room`'s effective roster currently includes any cross-Space or bounded-thread
    /// Guest.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn room_has_guests(&self, room: RoomId) -> Result<bool, DbError> {
        Ok(self.snapshot().await?.room_has_guests(room))
    }

    /// Whether `agent` participates in `room` strictly as a guest (`thread_guest` or
    /// `channel_guest`).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn agent_is_guest_in(&self, room: RoomId, agent: &AgentId) -> Result<bool, DbError> {
        let Some(meta) = self.scopes.meta(room).await? else {
            return Ok(false);
        };
        let stored = self.scopes.roster(room).await?;
        if stored.is_empty() && meta.lifetime == ScopeLifetime::Bounded {
            return Ok(self
                .snapshot()
                .await?
                .roster(room)
                .into_iter()
                .any(|e| e.agent == *agent && e.role.is_guest()));
        }
        Ok(stored
            .into_iter()
            .any(|e| e.agent == *agent && e.role.is_guest()))
    }

    /// Whether `agent` in `room` may access host-Space memory (fail-closed if audience cannot be
    /// built).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn agent_space_memory_allowed(
        &self,
        room: RoomId,
        agent: &AgentId,
    ) -> Result<bool, DbError> {
        Ok(self
            .snapshot()
            .await?
            .agent_space_memory_allowed(room, agent))
    }

    /// History-sharing policy for `agent` in `room`: `(share_past_messages, cutoff_message_id)`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn member_history_policy(
        &self,
        room: RoomId,
        agent: &AgentId,
    ) -> Result<Option<(bool, Option<opensecond_core::MessageId>)>, DbError> {
        let roster = self.roster(room).await?;
        Ok(roster
            .into_iter()
            .find(|e| e.agent == *agent)
            .map(|e| (e.share_past_messages, e.history_cutoff_message_id)))
    }

    /// Every Scope, its roster and its external connections, now.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn snapshot(&self) -> Result<ScopeSnapshot, DbError> {
        let metas = self
            .scopes
            .all_meta()
            .await?
            .into_iter()
            .map(|meta| (meta.room, meta))
            .collect();
        let all_agents = self.agents.list().await?;
        let dm_agents = all_agents
            .iter()
            .filter_map(|agent| agent.dm_room_id.map(|r| (r, agent.id.clone())))
            .collect();
        let mut agents: BTreeMap<AgentId, Agent> = all_agents
            .into_iter()
            .map(|agent| (agent.id.clone(), agent))
            .collect();
        agents.entry(AgentId::MAIN).or_insert_with(Agent::main);
        Ok(ScopeSnapshot {
            metas,
            stored: self.scopes.rosters().await?,
            external: self.scopes.external().await?,
            dm_agents,
            agents,
            at: Some(self.clock.now()),
        })
    }

    /// Loads all configured Agents and hydrates an authoritative `opensecond-rebac` [`SpaceAccess`]
    /// index over their `home_space` and `principal_kind` bindings.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn agent_space_access(
        &self,
    ) -> Result<(SpaceAccess, BTreeMap<AgentId, Agent>), DbError> {
        let all = self.agents.list().await?;
        let mut map: BTreeMap<AgentId, Agent> =
            all.into_iter().map(|a| (a.id.clone(), a)).collect();
        map.entry(AgentId::MAIN).or_insert_with(Agent::main);
        let mut access = SpaceAccess::new().map_err(|err| DbError::CorruptValue {
            column: "configured_agents.home_space",
            value: err.to_string(),
        })?;
        for agent in map.values() {
            if let Err(err) =
                access.bind_agent_space(&agent.id, agent.home_space, agent.principal_kind)
            {
                tracing::warn!(agent = %agent.id, %err, "skipping corrupt agent Space binding");
            }
        }
        Ok((access, map))
    }

    /// Reads the [`SpaceKind`] of `space`, if it exists.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn space_kind(&self, space: SpaceId) -> Result<Option<SpaceKind>, DbError> {
        Ok(self.spaces.get(space).await?.map(|s| s.kind))
    }

    /// Every Agent record, its display name, and the map from DM room id to Agent id, read once.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn agents_and_names(
        &self,
    ) -> Result<
        (
            BTreeMap<AgentId, Agent>,
            BTreeMap<AgentId, String>,
            BTreeMap<RoomId, AgentId>,
        ),
        DbError,
    > {
        let all_agents = self.agents.list().await?;
        let dm_agents = all_agents
            .iter()
            .filter_map(|agent| agent.dm_room_id.map(|r| (r, agent.id.clone())))
            .collect();
        let mut names: BTreeMap<AgentId, String> = all_agents
            .iter()
            .map(|agent| (agent.id.clone(), agent.name.clone()))
            .collect();
        names
            .entry(AgentId::MAIN)
            .or_insert_with(|| "Main".to_owned());
        let mut agents: BTreeMap<AgentId, Agent> = all_agents
            .into_iter()
            .map(|agent| (agent.id.clone(), agent))
            .collect();
        agents.entry(AgentId::MAIN).or_insert_with(Agent::main);
        Ok((agents, names, dm_agents))
    }

    /// Fast single-room check matching `ScopeSnapshot::audience().space_memory_allowed(room)` by
    /// loading only `room` and its ancestor chain instead of all rooms and rosters.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn space_memory_allowed(&self, room: RoomId) -> Result<bool, DbError> {
        let mut metas = BTreeMap::new();
        let mut chain = Vec::new();
        let mut current = room;
        for _ in 0..=opensecond_core::tree::MAX_TREE_DEPTH {
            if metas.contains_key(&current) {
                break;
            }
            let Some(meta) = self.scopes.meta(current).await? else {
                break;
            };
            chain.push(current);
            let next = (!meta.is_top_level()).then_some(meta.parent).flatten();
            metas.insert(current, meta);
            match next {
                Some(parent) => current = parent,
                None => break,
            }
        }
        if !metas.contains_key(&room) {
            return Ok(true);
        }
        let (stored_res, external_res, agents_res) = tokio::join!(
            self.scopes.rosters_of(&chain),
            self.scopes.external(),
            self.agents_and_names(),
        );
        let (agents, _names, dm_agents) = agents_res?;
        let snapshot = ScopeSnapshot {
            metas,
            stored: stored_res?,
            external: external_res?,
            dm_agents,
            agents,
            at: Some(self.clock.now()),
        };
        Ok(snapshot
            .audience()
            .is_none_or(|audience| audience.space_memory_allowed(room)))
    }

    /// Every Agent's name, by id (the default Agent's is `Main`).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn agent_names(&self) -> Result<BTreeMap<AgentId, String>, DbError> {
        let mut names: BTreeMap<AgentId, String> = self
            .agents
            .list()
            .await?
            .into_iter()
            .map(|agent| (agent.id, agent.name))
            .collect();
        names
            .entry(AgentId::MAIN)
            .or_insert_with(|| "Main".to_owned());
        Ok(names)
    }

    /// The effective roster of `room` (see [`ScopeSnapshot::roster`]).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn roster(&self, room: RoomId) -> Result<Vec<RosterEntry>, DbError> {
        Ok(self.snapshot().await?.roster(room))
    }

    /// Writes `room`'s effective roster down when it was never written, so a change to it
    /// keeps its own Agent in it. Returns the roster as stored.
    ///
    /// # Errors
    ///
    /// [`ScopeStoreError`].
    pub async fn materialize(&self, room: RoomId) -> Result<Vec<RosterEntry>, ScopeStoreError> {
        let snapshot = self.snapshot().await?;
        if snapshot.stored.get(&room).is_some_and(|r| !r.is_empty()) {
            return Ok(snapshot.roster(room));
        }
        let roster = snapshot.roster(room);
        for entry in &roster {
            self.scopes.put_agent(room, entry).await?;
        }
        Ok(roster)
    }
}

#[cfg(test)]
mod tests {
    use opensecond_core::SpaceId;
    use opensecond_core::scope::{ScopeLifetime, Visibility};
    use opensecond_core::task::TaskId;

    use super::*;

    fn meta(id: i64, lifetime: ScopeLifetime, parent: Option<i64>) -> ScopeMeta {
        ScopeMeta {
            room: RoomId::new(id),
            space: SpaceId::PERSONAL,
            visibility: Visibility::Public,
            lifetime,
            parent: parent.map(RoomId::new),
            task: (lifetime == ScopeLifetime::Bounded).then(|| TaskId::new(id)),
            group_brief: None,
            group_brief_version: 0,
            group_brief_updated_by: None,
            lead_agent_id: None,
        }
    }

    #[test]
    fn a_task_scope_belongs_to_its_channels_agent() {
        let scribe = AgentId::parse("scribe").unwrap();
        let snapshot = ScopeSnapshot {
            metas: [
                meta(1, ScopeLifetime::Direct, None),
                meta(2, ScopeLifetime::Direct, None),
                meta(3, ScopeLifetime::Bounded, Some(2)),
                meta(4, ScopeLifetime::Bounded, Some(3)),
                meta(5, ScopeLifetime::Bounded, Some(1)),
            ]
            .into_iter()
            .map(|m| (m.room, m))
            .collect(),
            dm_agents: BTreeMap::from([
                (RoomId::MAIN, AgentId::MAIN),
                (RoomId::new(2), scribe.clone()),
            ]),
            ..ScopeSnapshot::default()
        };
        assert_eq!(snapshot.top_container(RoomId::new(4)), RoomId::new(2));
        assert_eq!(snapshot.dm_agent(RoomId::new(4)), Some(scribe.clone()));
        assert_eq!(snapshot.dm_agent(RoomId::new(5)), Some(AgentId::MAIN));
        let roster = snapshot.roster(RoomId::new(4));
        assert_eq!(roster.len(), 1);
        assert_eq!(roster[0].mode, AgentMode::Active);
        let audience = snapshot.audience().unwrap();
        // The scribe's direct DM can't read Main's Card: the scribe can't view Main. A Task under
        // Main can.
        assert!(!audience.contains(RoomId::new(2), RoomId::MAIN));
        assert!(audience.contains(RoomId::new(5), RoomId::MAIN));
    }

    #[test]
    fn audience_skips_disabled_and_corrupt_personal_external_agents() {
        let mut corrupt = Agent::main();
        corrupt.id = AgentId::LEGACY_ORPHANED;
        corrupt.enabled = false;
        corrupt.home_space = SpaceId::PERSONAL;
        corrupt.principal_kind = opensecond_core::agents::AgentPrincipalKind::ExternalPrincipal;
        let snapshot = ScopeSnapshot {
            metas: [(RoomId::MAIN, meta(1, ScopeLifetime::Direct, None))]
                .into_iter()
                .collect(),
            agents: BTreeMap::from([
                (AgentId::MAIN, Agent::main()),
                (corrupt.id.clone(), corrupt),
            ]),
            ..ScopeSnapshot::default()
        };
        assert!(snapshot.audience().is_some());
    }

    #[tokio::test]
    async fn fast_space_memory_allowed_matches_full_audience() {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("scopes.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let clock: std::sync::Arc<dyn Clock> = std::sync::Arc::new(opensecond_core::SystemClock);
        let svc = ScopeService::new(&db, clock);
        let now = jiff::Timestamp::UNIX_EPOCH;
        let chan = svc
            .store()
            .create_channel(
                opensecond_db::NewChannel {
                    name: "general".to_owned(),
                    space: SpaceId::PERSONAL,
                    visibility: Visibility::Public,
                    agents: vec![(AgentId::MAIN, AgentMode::Active)],
                    by: None,
                },
                now,
            )
            .await
            .unwrap();
        let full = svc.snapshot().await.unwrap().audience().unwrap();
        assert_eq!(
            svc.space_memory_allowed(RoomId::MAIN).await.unwrap(),
            full.space_memory_allowed(RoomId::MAIN)
        );
        assert_eq!(
            svc.space_memory_allowed(chan.id).await.unwrap(),
            full.space_memory_allowed(chan.id)
        );
        db.close().await.unwrap();
    }

    #[test]
    fn lead_agent_and_primary_agent_follow_dm_lead_enabled_and_roster_invariants() {
        let lead = AgentId::parse("lead").unwrap();
        let peer = AgentId::parse("peer").unwrap();
        let mut lead_record = Agent::main();
        lead_record.id = lead.clone();
        lead_record.enabled = true;
        let mut peer_record = Agent::main();
        peer_record.id = peer.clone();
        peer_record.enabled = true;

        let mut dm_meta = meta(2, ScopeLifetime::Direct, None);
        dm_meta.lead_agent_id = Some(lead.clone());
        let mut channel_meta = meta(3, ScopeLifetime::Ongoing, None);
        channel_meta.lead_agent_id = Some(lead.clone());
        let no_lead_meta = meta(4, ScopeLifetime::Ongoing, None);

        let entry = |agent: AgentId, mode: AgentMode| RosterEntry {
            agent,
            mode,
            lane_policy: LanePolicy::PerChannel,
            role: ScopeRole::Member,
            share_past_messages: true,
            history_cutoff_message_id: None,
            added_by: None,
            added_at: jiff::Timestamp::UNIX_EPOCH,
        };

        let snapshot = ScopeSnapshot {
            metas: [dm_meta, channel_meta.clone(), no_lead_meta]
                .into_iter()
                .map(|m| (m.room, m))
                .collect(),
            stored: BTreeMap::from([(
                RoomId::new(3),
                vec![
                    entry(lead.clone(), AgentMode::Active),
                    entry(peer.clone(), AgentMode::Mention),
                ],
            )]),
            dm_agents: BTreeMap::from([(RoomId::new(2), peer.clone())]),
            agents: BTreeMap::from([
                (lead.clone(), lead_record.clone()),
                (peer.clone(), peer_record),
            ]),
            ..ScopeSnapshot::default()
        };

        // DM room always prefers its DM owner over any lead_agent_id.
        assert_eq!(snapshot.primary_agent(RoomId::new(2)), Some(peer));
        // Ongoing channel with enabled lead on roster resolves to the lead.
        assert_eq!(snapshot.lead_agent(RoomId::new(3)), Some(lead.clone()));
        assert_eq!(snapshot.primary_agent(RoomId::new(3)), Some(lead.clone()));
        // Ongoing channel without lead_agent_id returns None.
        assert_eq!(snapshot.lead_agent(RoomId::new(4)), None);
        assert_eq!(snapshot.primary_agent(RoomId::new(4)), None);

        // Disabled lead is ignored.
        let mut disabled = snapshot.clone();
        disabled.agents.get_mut(&lead).unwrap().enabled = false;
        assert_eq!(disabled.lead_agent(RoomId::new(3)), None);
        assert_eq!(disabled.primary_agent(RoomId::new(3)), None);

        // Lead removed from roster is ignored.
        let mut unrostered = snapshot.clone();
        unrostered.stored.insert(
            RoomId::new(3),
            vec![entry(AgentId::MAIN, AgentMode::Active)],
        );
        assert_eq!(unrostered.lead_agent(RoomId::new(3)), None);
        assert_eq!(unrostered.primary_agent(RoomId::new(3)), None);

        // AgentId::MAIN as lead on roster is accepted without requiring an agents map entry.
        let mut main_lead = snapshot;
        main_lead
            .metas
            .get_mut(&RoomId::new(3))
            .unwrap()
            .lead_agent_id = Some(AgentId::MAIN);
        main_lead.stored.insert(
            RoomId::new(3),
            vec![entry(AgentId::MAIN, AgentMode::Active)],
        );
        assert_eq!(main_lead.lead_agent(RoomId::new(3)), Some(AgentId::MAIN));
        assert_eq!(main_lead.primary_agent(RoomId::new(3)), Some(AgentId::MAIN));
    }
}
