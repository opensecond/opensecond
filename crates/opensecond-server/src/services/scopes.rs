//! Scopes as the server sees them (ADR 0045): every room with its Space, visibility and
//! lifetime, its effective roster of Agents, its external connections, and the [`Audience`]
//! built from them for audience containment.
//!
//! A room whose roster was never written has its **own Agent** as its one `active` member: the
//! configured Agent whose room it is, or, for a bounded Scope, the own Agent of its nearest
//! Channel; the default Agent for every other room. So a server that never touched a roster
//! behaves as it did with one assistant per room.

use std::collections::BTreeMap;

use opensecond_core::agents::AgentId;
use opensecond_core::scope::{
    AgentMode, Audience, ExternalConnection, LanePolicy, Participant, RosterEntry, ScopeMeta,
    ScopeNode, ScopeRole, Visibility, owner_subject,
};
use opensecond_core::{Clock, RoomId};
use opensecond_db::{AgentStore, Database, DbError, ScopeStore, ScopeStoreError};

/// Every Scope with its effective roster and external connections, read at one time.
#[derive(Clone, Debug, Default)]
pub struct ScopeSnapshot {
    /// Every room as a Scope.
    pub metas: BTreeMap<RoomId, ScopeMeta>,
    /// The rosters that were written.
    pub stored: BTreeMap<RoomId, Vec<RosterEntry>>,
    /// The standing external connections.
    pub external: Vec<ExternalConnection>,
    /// Each configured Agent's own room.
    pub agent_rooms: BTreeMap<RoomId, AgentId>,
    /// When it was read (rosters made up for rooms without one are added at this time).
    pub at: Option<jiff::Timestamp>,
}

impl ScopeSnapshot {
    /// The nearest Channel of `room`: itself when it is ongoing, else its nearest ongoing
    /// ancestor (Main when the chain is broken).
    #[must_use]
    pub fn top_channel(&self, room: RoomId) -> RoomId {
        let mut current = room;
        for _ in 0..=opensecond_core::tree::MAX_TREE_DEPTH {
            match self.metas.get(&current) {
                Some(meta) if meta.is_ongoing() => return current,
                Some(ScopeMeta {
                    parent: Some(parent),
                    ..
                }) => current = *parent,
                _ => break,
            }
        }
        RoomId::MAIN
    }

    /// The Agent `room` belongs to: the configured Agent whose room its nearest Channel is, or
    /// the default Agent.
    #[must_use]
    pub fn own_agent(&self, room: RoomId) -> AgentId {
        self.agent_rooms
            .get(&self.top_channel(room))
            .cloned()
            .unwrap_or(AgentId::MAIN)
    }

    /// `room`'s roster: the one written, else its own Agent as its one `active` member.
    #[must_use]
    pub fn roster(&self, room: RoomId) -> Vec<RosterEntry> {
        match self.stored.get(&room) {
            Some(stored) if !stored.is_empty() => stored.clone(),
            _ => vec![RosterEntry {
                agent: self.own_agent(room),
                mode: AgentMode::Active,
                lane_policy: LanePolicy::PerChannel,
                role: ScopeRole::Member,
                added_by: None,
                added_at: self.at.unwrap_or(jiff::Timestamp::UNIX_EPOCH),
            }],
        }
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
        let members = self.metas.values().map(|m| (m.space, owner.clone()));
        match Audience::build(nodes, members.collect::<Vec<_>>()) {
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
    clock: std::sync::Arc<dyn Clock>,
}

impl ScopeService {
    /// A service over `db`.
    #[must_use]
    pub fn new(db: &Database, clock: std::sync::Arc<dyn Clock>) -> Self {
        Self {
            scopes: db.scopes(),
            agents: db.agents(),
            clock,
        }
    }

    /// The store.
    #[must_use]
    pub fn store(&self) -> &ScopeStore {
        &self.scopes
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
        let agent_rooms = self
            .agents
            .list()
            .await?
            .into_iter()
            .filter(|agent| !agent.id.is_main())
            .map(|agent| (agent.room, agent.id))
            .collect();
        Ok(ScopeSnapshot {
            metas,
            stored: self.scopes.rosters().await?,
            external: self.scopes.external().await?,
            agent_rooms,
            at: Some(self.clock.now()),
        })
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
        }
    }

    #[test]
    fn a_task_scope_belongs_to_its_channels_agent() {
        let scribe = AgentId::parse("scribe").unwrap();
        let snapshot = ScopeSnapshot {
            metas: [
                meta(1, ScopeLifetime::Ongoing, None),
                meta(2, ScopeLifetime::Ongoing, Some(1)),
                meta(3, ScopeLifetime::Bounded, Some(2)),
                meta(4, ScopeLifetime::Bounded, Some(3)),
                meta(5, ScopeLifetime::Bounded, Some(1)),
            ]
            .into_iter()
            .map(|m| (m.room, m))
            .collect(),
            agent_rooms: BTreeMap::from([(RoomId::new(2), scribe.clone())]),
            ..ScopeSnapshot::default()
        };
        assert_eq!(snapshot.top_channel(RoomId::new(4)), RoomId::new(2));
        assert_eq!(snapshot.own_agent(RoomId::new(4)), scribe);
        assert_eq!(snapshot.own_agent(RoomId::new(5)), AgentId::MAIN);
        let roster = snapshot.roster(RoomId::new(4));
        assert_eq!(roster.len(), 1);
        assert_eq!(roster[0].mode, AgentMode::Active);
        let audience = snapshot.audience().unwrap();
        // The scribe's Channel can't read Main's Card: the scribe can't view Main. A Task under
        // Main can.
        assert!(!audience.contains(RoomId::new(2), RoomId::MAIN));
        assert!(audience.contains(RoomId::new(5), RoomId::MAIN));
    }
}

/// Why a Scope route was refused or failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ScopeError {
    /// No such room.
    #[error("no such room")]
    NotFound,
    /// The request was refused; the text says why.
    #[error("{0}")]
    Refused(String),
    /// The database failed.
    #[error(transparent)]
    Database(#[from] DbError),
}

impl From<ScopeStoreError> for ScopeError {
    fn from(error: ScopeStoreError) -> Self {
        match error {
            ScopeStoreError::NotFound(_) => Self::NotFound,
            ScopeStoreError::Db(error) => Self::Database(error),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<crate::services::agent_turns::AgentTurnError> for ScopeError {
    fn from(error: crate::services::agent_turns::AgentTurnError) -> Self {
        match error {
            crate::services::agent_turns::AgentTurnError::Db(error) => Self::Database(error),
            other => Self::Refused(other.to_string()),
        }
    }
}

/// What the Scope routes do: Channels, rosters, stars and external connections.
#[derive(Clone, Debug)]
pub struct ScopeRoutes {
    turns: crate::services::agent_turns::AgentTurns,
    rooms: opensecond_db::RoomStore,
    clock: std::sync::Arc<dyn Clock>,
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
        }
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
            visibility: meta.visibility.as_str().to_owned(),
            kind: meta.lifetime.as_str().to_owned(),
            task: meta.task.map(crate::convert::task_to_api),
            parent: meta.parent.map(crate::convert::room_to_api),
            starred,
            agents: crate::services::state::scope_agents(&snapshot.roster(room), &names),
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
    /// [`ScopeError::Refused`] for a bad name, visibility, Agent or mode.
    pub async fn create_channel(
        &self,
        new: opensecond_api::scopes::NewChannel,
    ) -> Result<opensecond_api::scopes::ScopeView, ScopeError> {
        let name = new.name.trim();
        if name.is_empty() {
            return Err(ScopeError::Refused("a Channel needs a name".to_owned()));
        }
        let visibility = match new.visibility.as_deref() {
            None => Visibility::Private,
            Some(word) => Visibility::parse(word)
                .ok_or_else(|| ScopeError::Refused(format!("{word:?} is not public or private")))?,
        };
        let mut agents = Vec::new();
        for wanted in &new.agents {
            let entry = self.entry(wanted).await?;
            agents.push((entry.agent, entry.mode));
        }
        if agents.is_empty() {
            agents.push((AgentId::MAIN, AgentMode::Active));
        }
        let made = self
            .scopes()
            .store()
            .create_channel(
                opensecond_db::NewChannel {
                    name: name.to_owned(),
                    space: opensecond_core::SpaceId::PERSONAL,
                    visibility,
                    agents,
                    by: Some(opensecond_core::scope::OWNER_USER.to_owned()),
                },
                self.clock.now(),
            )
            .await?;
        self.view(made.id).await
    }

    /// Replaces `room`'s roster (and, with a visibility, makes it `#` or `🔒`).
    ///
    /// # Errors
    ///
    /// [`ScopeError::NotFound`]; [`ScopeError::Refused`] for a bad Agent, mode or policy.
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
                .ok_or_else(|| ScopeError::Refused(format!("{word:?} is not public or private")))?,
        };
        let mut wanted = Vec::new();
        for agent in &change.agents {
            let mut entry = self.entry(agent).await?;
            if entry.lane_policy == LanePolicy::PerAgent
                && (!meta.is_ongoing() || visibility == Visibility::Private)
            {
                return Err(ScopeError::Refused(
                    "one session across Channels is only for public Channels".to_owned(),
                ));
            }
            if !meta.is_ongoing() {
                entry.lane_policy = LanePolicy::PerChannel;
            }
            wanted.push(entry);
        }
        if visibility != meta.visibility {
            self.scopes()
                .store()
                .set_visibility(room, visibility)
                .await?;
        }
        let before = self.scopes().materialize(room).await?;
        for old in &before {
            if !wanted.iter().any(|w| w.agent == old.agent) {
                self.scopes().store().remove_agent(room, &old.agent).await?;
            }
        }
        for entry in &wanted {
            let joined = !before.iter().any(|old| old.agent == entry.agent);
            self.scopes().store().put_agent(room, entry).await?;
            if joined {
                self.turns.joined(room, &entry.agent).await?;
            }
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
            return Err(ScopeError::Refused(
                "say how to reach them: an address".to_owned(),
            ));
        }
        let role = match new.role.as_deref() {
            None => ScopeRole::ThreadGuest,
            Some(word) => ScopeRole::parse(word).ok_or_else(|| {
                ScopeError::Refused(format!("{word:?} is not member or thread_guest"))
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

    /// A roster entry from the wire, for an Agent the server knows.
    async fn entry(
        &self,
        wanted: &opensecond_api::scopes::RosterAgent,
    ) -> Result<RosterEntry, ScopeError> {
        let agent = AgentId::parse(wanted.agent.trim())
            .map_err(|_| ScopeError::Refused(format!("{:?} is not an Agent", wanted.agent)))?;
        if !self.scopes().agent_names().await?.contains_key(&agent) {
            return Err(ScopeError::Refused(format!("there is no Agent {agent}")));
        }
        let mode = match wanted.mode.as_deref() {
            None => AgentMode::Active,
            Some(word) => AgentMode::parse(word).ok_or_else(|| {
                ScopeError::Refused(format!("{word:?} is not active, listen or mention"))
            })?,
        };
        let lane_policy = match wanted.lane_policy.as_deref() {
            None => LanePolicy::PerChannel,
            Some(word) => LanePolicy::parse(word).ok_or_else(|| {
                ScopeError::Refused(format!("{word:?} is not per_channel or per_agent"))
            })?,
        };
        Ok(RosterEntry {
            agent,
            mode,
            lane_policy,
            role: ScopeRole::Member,
            added_by: Some(opensecond_core::scope::OWNER_USER.to_owned()),
            added_at: self.clock.now(),
        })
    }
}
