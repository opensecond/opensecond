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
    ScopeMeta, ScopeNode, ScopeRefusal, ScopeRole, Visibility, check_agent_roster_membership,
    check_role, owner_subject,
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

/// Why a Scope route was refused or failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ScopeError {
    /// No such room.
    #[error("no such room")]
    NotFound,
    /// The request was refused (400); the text says why, with an optional wire code.
    #[error("{message}")]
    Refused {
        /// Human-readable reason.
        message: String,
        /// Optional stable machine-readable code (`ErrorBody.code`).
        code: Option<&'static str>,
    },
    /// Space or principal isolation refused membership (403).
    #[error("{message}")]
    Forbidden {
        /// Human-readable reason.
        message: String,
        /// Stable machine-readable code (`ErrorBody.code`).
        code: &'static str,
    },
    /// The database failed.
    #[error(transparent)]
    Database(#[from] DbError),
}

impl ScopeError {
    fn refused(message: impl Into<String>) -> Self {
        Self::Refused {
            message: message.into(),
            code: None,
        }
    }

    fn from_refusal(refusal: &ScopeRefusal) -> Self {
        if refusal.is_forbidden() {
            Self::Forbidden {
                message: refusal.to_string(),
                code: refusal.code(),
            }
        } else {
            Self::Refused {
                message: refusal.to_string(),
                code: Some(refusal.code()),
            }
        }
    }
}

impl From<ScopeStoreError> for ScopeError {
    fn from(error: ScopeStoreError) -> Self {
        match error {
            ScopeStoreError::NotFound(_) => Self::NotFound,
            ScopeStoreError::Refused(refusal) => Self::from_refusal(&refusal),
            ScopeStoreError::Db(error) => Self::Database(error),
            other => Self::refused(other.to_string()),
        }
    }
}

impl From<crate::services::agent_turns::AgentTurnError> for ScopeError {
    fn from(error: crate::services::agent_turns::AgentTurnError) -> Self {
        match error {
            crate::services::agent_turns::AgentTurnError::Db(error) => Self::Database(error),
            other => Self::refused(other.to_string()),
        }
    }
}

/// What the Scope routes do: Channels, rosters, stars and external connections.
#[derive(Clone, Debug)]
pub struct ScopeRoutes {
    turns: crate::services::agent_turns::AgentTurns,
    rooms: opensecond_db::RoomStore,
    clock: std::sync::Arc<dyn Clock>,
    messages: Option<opensecond_db::MessageStore>,
    execution_gate: Option<crate::services::execution_gate::ExecutionGateService>,
    talk: Option<crate::services::talk::TalkService>,
}

impl ScopeRoutes {
    /// Over `turns` (its Scopes) and `rooms`.
    #[must_use]
    pub fn new(
        turns: crate::services::agent_turns::AgentTurns,
        rooms: opensecond_db::RoomStore,
        clock: std::sync::Arc<dyn Clock>,
    ) -> Self {
        Self {
            turns,
            rooms,
            clock,
            messages: None,
            execution_gate: None,
            talk: None,
        }
    }

    /// Attaches message lookup (for capturing join cutoffs) and removal fencing hooks.
    #[must_use]
    pub fn with_fencing(
        mut self,
        messages: opensecond_db::MessageStore,
        execution_gate: crate::services::execution_gate::ExecutionGateService,
        talk: crate::services::talk::TalkService,
    ) -> Self {
        self.messages = Some(messages);
        self.execution_gate = Some(execution_gate);
        self.talk = Some(talk);
        self
    }

    fn scopes(&self) -> &ScopeService {
        self.turns.scopes()
    }

    /// `room` as a Scope.
    ///
    /// # Errors
    ///
    /// [`ScopeError::NotFound`] or [`ScopeError::Database`].
    pub async fn view(
        &self,
        room: RoomId,
    ) -> Result<opensecond_api::scopes::ScopeView, ScopeError> {
        let Some(row) = self.rooms.get(room).await? else {
            return Err(ScopeError::NotFound);
        };
        let snapshot = self.scopes().snapshot().await?;
        let Some(meta) = snapshot.metas.get(&room) else {
            return Err(ScopeError::NotFound);
        };
        let names = self.scopes().agent_names().await?;
        let space_names = self.scopes().space_names().await?;
        let starred = self
            .scopes()
            .store()
            .stars(crate::services::state::STAR_USER)
            .await?
            .iter()
            .any(|(id, _)| *id == room);
        Ok(opensecond_api::scopes::ScopeView {
            room: crate::convert::room_to_api(room),
            name: row.name,
            space: meta.space.get(),
            space_name: space_names.get(&meta.space).cloned(),
            group_brief: row.group_brief,
            group_brief_version: u32::try_from(row.group_brief_version.max(0)).unwrap_or(0),
            group_brief_updated_by: row.group_brief_updated_by,
            lead_agent_id: row
                .lead_agent_id
                .as_ref()
                .map(|id| opensecond_api::ids::ConfiguredAgentId::new(id.as_str())),
            visibility: meta.visibility.as_str().to_owned(),
            kind: meta.lifetime.as_str().to_owned(),
            task: meta.task.map(crate::convert::task_to_api),
            parent: meta.parent.map(crate::convert::room_to_api),
            starred,
            agents: crate::services::state::scope_agents(
                &snapshot.roster(room),
                &names,
                &snapshot.agents,
                &space_names,
                meta.lead_agent_id.as_ref(),
            ),
            external_connections: snapshot
                .external_of(room)
                .map(crate::services::state::external_to_api)
                .collect(),
        })
    }

    /// Makes a Channel.
    ///
    /// # Errors
    ///
    /// [`ScopeError::Refused`] for a bad name, space, visibility, Agent or mode;
    /// [`ScopeError::Forbidden`] if an initial Agent belongs to another Space or is an external
    /// principal barred from this Channel.
    pub async fn create_channel(
        &self,
        new: opensecond_api::scopes::NewChannel,
    ) -> Result<opensecond_api::scopes::ScopeView, ScopeError> {
        let name = crate::services::rooms::validate_room_name(&new.name)
            .map_err(|err| ScopeError::refused(err.to_string()))?;
        let space = match new.space_id {
            None => SpaceId::PERSONAL,
            Some(id) if id <= 0 => {
                return Err(ScopeError::refused("spaceId must be a positive integer"));
            }
            Some(id) => SpaceId::new(id),
        };
        let Some(space_kind) = self.scopes().space_kind(space).await? else {
            return Err(ScopeError::refused(format!("no Space {}", space.get())));
        };
        let visibility = match new.visibility.as_deref() {
            None => match space_kind {
                SpaceKind::Personal => Visibility::Private,
                SpaceKind::Shared | SpaceKind::Agent => Visibility::Public,
            },
            Some(word) => Visibility::parse(word)
                .ok_or_else(|| ScopeError::refused(format!("{word:?} is not public or private")))?,
        };
        let channel_meta = ScopeMeta {
            room: RoomId::new(1),
            space,
            visibility,
            lifetime: ScopeLifetime::Ongoing,
            parent: Some(RoomId::MAIN),
            task: None,
            group_brief: None,
            group_brief_version: 0,
            group_brief_updated_by: None,
            lead_agent_id: None,
        };
        let entries = self
            .validated_entries(&new.agents, &channel_meta, space_kind, visibility)
            .await?;
        let mut agents: Vec<(AgentId, AgentMode)> =
            entries.into_iter().map(|e| (e.agent, e.mode)).collect();
        if agents.is_empty() && space == SpaceId::PERSONAL {
            agents.push((AgentId::MAIN, AgentMode::Active));
        }
        let made = self
            .scopes()
            .store()
            .create_channel(
                opensecond_db::NewChannel {
                    name,
                    space,
                    visibility,
                    agents,
                    by: Some(opensecond_core::scope::OWNER_USER.to_owned()),
                },
                self.clock.now(),
            )
            .await?;
        self.view(made.id).await
    }

    /// Replaces `room`'s roster (and, with a visibility, makes it `#` or `🔒`), enforcing strict
    /// Space + principal isolation before mutating stored rows.
    ///
    /// # Errors
    ///
    /// [`ScopeError::NotFound`]; [`ScopeError::Refused`] for a bad Agent, mode, policy or guest
    /// in a Channel; [`ScopeError::Forbidden`] for cross-Space or external-principal isolation
    /// violations.
    pub async fn set_roster(
        &self,
        room: RoomId,
        change: opensecond_api::scopes::RosterChange,
    ) -> Result<opensecond_api::scopes::ScopeView, ScopeError> {
        let Some(meta) = self.scopes().store().meta(room).await? else {
            return Err(ScopeError::NotFound);
        };
        let visibility = match change.visibility.as_deref() {
            None => meta.visibility,
            Some(word) => Visibility::parse(word)
                .ok_or_else(|| ScopeError::refused(format!("{word:?} is not public or private")))?,
        };
        let space_kind = self
            .scopes()
            .space_kind(meta.space)
            .await?
            .unwrap_or(SpaceKind::Shared);
        let wanted = self
            .validated_entries(&change.agents, &meta, space_kind, visibility)
            .await?;
        if visibility != meta.visibility {
            self.scopes()
                .store()
                .set_visibility(room, visibility)
                .await?;
        }
        let before = self.scopes().materialize(room).await?;
        let before_by_agent: BTreeMap<AgentId, RosterEntry> = before
            .iter()
            .cloned()
            .map(|entry| (entry.agent.clone(), entry))
            .collect();
        let latest_id = match &self.messages {
            Some(messages) => messages.latest_id_in(room).await?,
            None => None,
        };
        for old in &before {
            if !wanted.iter().any(|w| w.agent == old.agent) {
                self.scopes().store().remove_agent(room, &old.agent).await?;
                drop(self.turns.reset_cursor(room, &old.agent).await);
                if meta.lead_agent_id.as_ref() == Some(&old.agent) {
                    drop(self.rooms.set_lead_agent(room, None).await);
                    self.turns.forget_room(room).await;
                }
                if let Some(gate) = &self.execution_gate {
                    gate.on_member_removed(room, &old.agent).await;
                }
                if let Some(talk) = &self.talk {
                    talk.cancel_agent_in_room(room, &old.agent);
                }
            }
        }
        for mut entry in wanted {
            let joined = if let Some(prev) = before_by_agent.get(&entry.agent) {
                entry.share_past_messages = prev.share_past_messages;
                entry.history_cutoff_message_id = prev.history_cutoff_message_id;
                entry.added_at = prev.added_at;
                false
            } else {
                if !entry.share_past_messages {
                    entry.history_cutoff_message_id = latest_id;
                }
                true
            };
            self.scopes().store().put_agent(room, &entry).await?;
            if joined {
                self.turns.joined(room, &entry.agent).await?;
            }
        }
        self.view(room).await
    }

    /// Invites an Agent (including cross-Space internal specialists and external-principal
    /// agents) as an isolated `thread_guest` in a bounded Thread or Task.
    ///
    /// # Errors
    ///
    /// [`ScopeError::NotFound`] if `room` does not exist; [`ScopeError::Refused`] if `room` is
    /// an ongoing Channel (`guest_in_channel`), `agent` is unknown, or `mode` is invalid.
    pub async fn invite_guest(
        &self,
        room: RoomId,
        new: opensecond_api::scopes::NewThreadGuest,
    ) -> Result<opensecond_api::scopes::ScopeView, ScopeError> {
        let Some(meta) = self.scopes().store().meta(room).await? else {
            return Err(ScopeError::NotFound);
        };
        check_role(meta.lifetime, ScopeRole::ThreadGuest)
            .map_err(|r| ScopeError::from_refusal(&r))?;
        let agent = AgentId::parse(new.agent.trim())
            .map_err(|_| ScopeError::refused(format!("{:?} is not an Agent", new.agent)))?;
        let (_, agents_map) = self.scopes().agent_space_access().await?;
        if !agents_map.contains_key(&agent) {
            return Err(ScopeError::refused(format!("there is no Agent {agent}")));
        }
        let mode = match new.mode.as_deref() {
            None => AgentMode::Mention,
            Some(word) => AgentMode::parse(word).ok_or_else(|| {
                ScopeError::refused(format!("{word:?} is not active, listen or mention"))
            })?,
        };
        let before = self.scopes().materialize(room).await?;
        let existing = before.into_iter().find(|old| old.agent == agent);
        let joined = existing.is_none();
        let (share_past_messages, history_cutoff_message_id, added_at) =
            if let Some(prev) = existing {
                (
                    prev.share_past_messages,
                    prev.history_cutoff_message_id,
                    prev.added_at,
                )
            } else {
                let cutoff = match &self.messages {
                    Some(messages) => messages.latest_id_in(room).await?,
                    None => None,
                };
                (false, cutoff, self.clock.now())
            };
        let entry = RosterEntry {
            agent: agent.clone(),
            mode,
            lane_policy: LanePolicy::PerChannel,
            role: ScopeRole::ThreadGuest,
            share_past_messages,
            history_cutoff_message_id,
            added_by: Some(opensecond_core::scope::OWNER_USER.to_owned()),
            added_at,
        };
        self.scopes().store().put_agent(room, &entry).await?;
        if joined {
            self.turns.joined(room, &agent).await?;
        }
        self.view(room).await
    }

    /// Stars (`on`) or unstars `room` for the person.
    ///
    /// # Errors
    ///
    /// [`ScopeError::NotFound`] or [`ScopeError::Database`].
    pub async fn star(
        &self,
        room: RoomId,
        on: bool,
    ) -> Result<opensecond_api::scopes::ScopeView, ScopeError> {
        let user = crate::services::state::STAR_USER;
        if on {
            self.scopes()
                .store()
                .star(user, room, self.clock.now())
                .await?;
        } else {
            if self.rooms.get(room).await?.is_none() {
                return Err(ScopeError::NotFound);
            }
            self.scopes().store().unstar(user, room).await?;
        }
        self.view(room).await
    }

    /// Lets someone from outside the Space into `room`.
    ///
    /// # Errors
    ///
    /// [`ScopeError::NotFound`]; [`ScopeError::Refused`] for no address, an unknown role or a
    /// guest in a Channel.
    pub async fn invite(
        &self,
        room: RoomId,
        new: opensecond_api::scopes::NewExternalConnection,
    ) -> Result<opensecond_api::scopes::ExternalConnection, ScopeError> {
        let address = new.address.trim();
        if address.is_empty() {
            return Err(ScopeError::refused("say how to reach them: an address"));
        }
        let role = match new.role.as_deref() {
            None => ScopeRole::ThreadGuest,
            Some(word) => ScopeRole::parse(word).ok_or_else(|| {
                ScopeError::refused(format!("{word:?} is not member or thread_guest"))
            })?,
        };
        let made = self
            .scopes()
            .store()
            .invite(
                opensecond_db::NewExternal {
                    scope: room,
                    address: address.to_owned(),
                    name: new
                        .name
                        .map(|n| n.trim().to_owned())
                        .filter(|n| !n.is_empty()),
                    role,
                    invited_by: Some(opensecond_core::scope::OWNER_USER.to_owned()),
                },
                self.clock.now(),
            )
            .await?;
        Ok(crate::services::state::external_to_api(&made))
    }

    /// Takes external connection `id` back; whether it stood.
    ///
    /// # Errors
    ///
    /// [`ScopeError::Database`].
    pub async fn revoke(&self, id: i64) -> Result<bool, ScopeError> {
        Ok(self.scopes().store().revoke(id, self.clock.now()).await?)
    }

    /// Parses and validates all requested roster entries atomically against `meta`, `visibility`,
    /// `space_kind`, and `opensecond-rebac` `SpaceAccess` before any database writes happen.
    async fn validated_entries(
        &self,
        wanted: &[opensecond_api::scopes::RosterAgent],
        meta: &ScopeMeta,
        space_kind: SpaceKind,
        visibility: Visibility,
    ) -> Result<Vec<RosterEntry>, ScopeError> {
        let (access, agents_map) = self.scopes().agent_space_access().await?;
        let mut seen = BTreeSet::new();
        let mut entries = Vec::with_capacity(wanted.len());
        for raw in wanted {
            let mut entry = parse_roster_entry(raw, &agents_map, self.clock.now())?;
            if !seen.insert(entry.agent.clone()) {
                return Err(ScopeError::refused(format!(
                    "agent {} appears twice in the roster",
                    entry.agent
                )));
            }
            let agent_record = agents_map
                .get(&entry.agent)
                .ok_or_else(|| ScopeError::refused(format!("there is no Agent {}", entry.agent)))?;
            check_agent_roster_membership(&access, agent_record, meta, space_kind, entry.role)
                .map_err(|r| ScopeError::from_refusal(&r))?;
            if entry.lane_policy == LanePolicy::PerAgent
                && (!meta.is_ongoing()
                    || visibility == Visibility::Private
                    || entry.role.is_guest())
            {
                return Err(ScopeError::refused(
                    "one session across Channels is only for public Channels with members",
                ));
            }
            if !meta.is_ongoing() || entry.role.is_guest() {
                entry.lane_policy = LanePolicy::PerChannel;
            }
            entries.push(entry);
        }
        Ok(entries)
    }
}

fn parse_roster_entry(
    wanted: &opensecond_api::scopes::RosterAgent,
    agents_map: &BTreeMap<AgentId, Agent>,
    now: jiff::Timestamp,
) -> Result<RosterEntry, ScopeError> {
    let agent = AgentId::parse(wanted.agent.trim())
        .map_err(|_| ScopeError::refused(format!("{:?} is not an Agent", wanted.agent)))?;
    if !agents_map.contains_key(&agent) {
        return Err(ScopeError::refused(format!("there is no Agent {agent}")));
    }
    let role = match wanted.role.as_deref() {
        None => ScopeRole::Member,
        Some(word) => ScopeRole::parse(word).ok_or_else(|| {
            ScopeError::refused(format!("{word:?} is not member or thread_guest"))
        })?,
    };
    let mode = match wanted.mode.as_deref() {
        None => {
            if role == ScopeRole::ThreadGuest {
                AgentMode::Mention
            } else {
                AgentMode::Active
            }
        }
        Some(word) => AgentMode::parse(word).ok_or_else(|| {
            ScopeError::refused(format!("{word:?} is not active, listen or mention"))
        })?,
    };
    let lane_policy = match wanted.lane_policy.as_deref() {
        None => LanePolicy::PerChannel,
        Some(word) => LanePolicy::parse(word).ok_or_else(|| {
            ScopeError::refused(format!("{word:?} is not per_channel or per_agent"))
        })?,
    };
    Ok(RosterEntry {
        agent,
        mode,
        lane_policy,
        role,
        share_past_messages: !role.is_guest(),
        history_cutoff_message_id: None,
        added_by: Some(opensecond_core::scope::OWNER_USER.to_owned()),
        added_at: now,
    })
}
