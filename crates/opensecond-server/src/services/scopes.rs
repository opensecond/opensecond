//! Scope routes and errors layered on top of [`opensecond_server_chat::scopes`].
//!
//! Core [`ScopeSnapshot`] and [`ScopeService`] live in `opensecond-server-chat`. This wrapper
//! keeps [`ScopeRoutes`] and [`ScopeError`] in `opensecond-server` because they coordinate
//! `AgentTurns`, `ExecutionGateService`, `TalkService`, room validation, and state projection.

use std::collections::{BTreeMap, BTreeSet};

use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::scope::{
    AgentMode, LanePolicy, RosterEntry, ScopeLifetime, ScopeMeta, ScopeRefusal, ScopeRole,
    Visibility, check_agent_roster_membership, check_role,
};
use opensecond_core::space::SpaceKind;
use opensecond_core::{Clock, RoomId, SpaceId};
use opensecond_db::{DbError, ScopeStoreError};
pub use opensecond_server_chat::scopes::*;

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
