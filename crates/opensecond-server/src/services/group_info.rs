//! Group Info, member management, cross-Space Guest joining, per-member participation and
//! history sharing, centered system event pills, and grouped `@mention` candidates.

use std::collections::{BTreeMap, BTreeSet};

use opensecond_api::chat::{ChatMessage, GroupEventBlock, GroupEventKind, MessageBlock};
use opensecond_api::connections::{ConnectionKind, ConnectionStatus, ConnectionsQuery};
use opensecond_api::ids::ConfiguredAgentId;
use opensecond_api::room_notifications::NotificationMode as ApiNotificationMode;
use opensecond_api::scopes::{
    AddGroupMembersRequest, AgentMode as ApiAgentMode, GroupInfoCounts, GroupInfoResponse,
    GroupMemberMutationResponse, GroupMemberView, MentionCandidate, MentionCandidatesResponse,
    UpdateGroupMemberRequest,
};
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::group_info::{
    AgentAvailabilityStatus as CoreAvailability, GroupCandidateMembership, MentionCandidateItem,
    classify_group_candidate, default_group_member_mode, default_share_past_messages,
    derive_agent_availability, filter_and_partition_mention_candidates, format_brief_updated_pill,
    format_history_sharing_changed_pill, format_lead_changed_pill, format_member_added_pill,
    format_member_removed_pill, format_mode_changed_pill, role_for_group_join,
    validate_lead_agent_eligibility,
};
use opensecond_core::memory::recall::{Filter as RecallFilter, Found as RecallFound};
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::scope::{
    AgentMode, LanePolicy, OWNER_USER, RosterEntry, ScopeLifetime, ScopeRefusal,
    check_agent_roster_membership,
};
use opensecond_core::space::SpaceKind;
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{DbError, ScopeStoreError};

use crate::app::AppState;
use crate::convert::{message_to_api, room_to_api, timestamp_to_api};
use crate::services::agent_turns::AgentTurnError;
use crate::services::agents::wire::principal_kind_to_api;
use crate::services::chat::chat_lines;
use crate::services::message_blocks;
use crate::services::room_notifications::RoomNotificationError;
use crate::services::state::{STAR_USER, agent_mode_to_api, external_to_api};

/// Why a Group Info or member mutation request was refused or failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum GroupInfoError {
    /// No such room or group member.
    #[error("{0}")]
    NotFound(&'static str),
    /// The request was refused (400).
    #[error("{message}")]
    Refused {
        /// Human-readable reason.
        message: String,
        /// Optional stable machine-readable code.
        code: Option<&'static str>,
    },
    /// Space or principal isolation refused membership (403).
    #[error("{message}")]
    Forbidden {
        /// Human-readable reason.
        message: String,
        /// Stable machine-readable code.
        code: &'static str,
    },
    /// Storage failed.
    #[error(transparent)]
    Database(#[from] DbError),
}

impl GroupInfoError {
    fn refused(message: impl Into<String>) -> Self {
        Self::Refused {
            message: message.into(),
            code: None,
        }
    }

    fn refused_coded(message: impl Into<String>, code: &'static str) -> Self {
        Self::Refused {
            message: message.into(),
            code: Some(code),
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

impl From<ScopeStoreError> for GroupInfoError {
    fn from(error: ScopeStoreError) -> Self {
        match error {
            ScopeStoreError::NotFound(_) => Self::NotFound("no such room"),
            ScopeStoreError::Refused(refusal) => Self::from_refusal(&refusal),
            ScopeStoreError::Db(err) => Self::Database(err),
            other => Self::refused(other.to_string()),
        }
    }
}

impl From<AgentTurnError> for GroupInfoError {
    fn from(error: AgentTurnError) -> Self {
        match error {
            AgentTurnError::Db(err) => Self::Database(err),
            other => Self::refused(other.to_string()),
        }
    }
}

impl From<RoomNotificationError> for GroupInfoError {
    fn from(error: RoomNotificationError) -> Self {
        match error {
            RoomNotificationError::NotFound => Self::NotFound("no such room"),
            RoomNotificationError::Invalid(err) => Self::refused(err.to_string()),
            RoomNotificationError::Database(err) => Self::Database(err),
        }
    }
}

/// On-demand service backing Group Info, membership mutations, event pills, and `@mention`
/// candidates (adds zero fields to `AppState::Inner`).
#[derive(Clone, Debug)]
pub struct GroupInfoService {
    app: AppState,
}

impl GroupInfoService {
    /// Constructs a [`GroupInfoService`] over `app`.
    #[must_use]
    pub const fn new(app: AppState) -> Self {
        Self { app }
    }

    /// Reads the complete Group Info payload for `room`.
    ///
    /// # Errors
    ///
    /// [`GroupInfoError::NotFound`] or [`GroupInfoError::Database`].
    pub async fn get_info(&self, room: RoomId) -> Result<GroupInfoResponse, GroupInfoError> {
        let Some(row) = self.app.rooms().store().get(room).await? else {
            return Err(GroupInfoError::NotFound("no such room"));
        };
        let scopes = self.app.agent_turns().scopes();
        let snapshot = scopes.snapshot().await?;
        let Some(meta) = snapshot.metas.get(&room) else {
            return Err(GroupInfoError::NotFound("no such room"));
        };
        let space_names = scopes.space_names().await?;
        let space_name = space_name_for(&space_names, meta.space);
        let notifications = self.app.room_notifications().get(room).await?;
        let muted = notifications.effective_mode == ApiNotificationMode::Muted
            || notifications
                .notifications
                .muted_until
                .is_some_and(|until| until > self.app.clock().now().as_second());
        let starred = scopes
            .store()
            .stars(STAR_USER)
            .await?
            .iter()
            .any(|(id, _)| *id == room);
        let active_agents = self.app.live().active_agent_ids();
        let (members, mut app_keys) = self
            .build_member_views(
                &snapshot,
                room,
                row.lead_agent_id.as_ref(),
                &space_names,
                &active_agents,
            )
            .await;
        collect_space_connection_keys(&self.app, meta.space, &mut app_keys).await;
        let external_connections: Vec<_> =
            snapshot.external_of(room).map(external_to_api).collect();
        let agent_count = saturating_u32(members.len());
        let guest_count = saturating_u32(members.iter().filter(|m| m.is_guest).count());
        let member_count = 1u32
            .saturating_add(agent_count)
            .saturating_add(saturating_u32(external_connections.len()));
        let threads = self
            .app
            .rooms()
            .store()
            .count_bounded_children(room)
            .await?;
        let media = self.app.uploads().store().count_in_room(room).await?;
        let pinned = self.app.pinned_messages().count_in_room(room).await?;
        let archived = row.is_archived();
        Ok(GroupInfoResponse {
            room: room_to_api(room),
            name: row.name,
            space_id: meta.space.get(),
            space_name,
            visibility: meta.visibility.as_str().to_owned(),
            kind: meta.lifetime.as_str().to_owned(),
            archived,
            starred,
            group_brief: row.group_brief,
            group_brief_version: u32::try_from(row.group_brief_version.max(0)).unwrap_or(0),
            group_brief_updated_by: row.group_brief_updated_by,
            lead_agent_id: row
                .lead_agent_id
                .as_ref()
                .map(|id| ConfiguredAgentId::new(id.as_str())),
            member_count,
            agent_count,
            guest_count,
            members,
            notifications,
            muted,
            counts: GroupInfoCounts {
                threads,
                apps_tools: saturating_u32(app_keys.len()),
                media,
                pinned,
            },
            external_connections,
        })
    }

    /// Adds one or more agents (same-Space teammates or cross-Space Guests) to `room`, captures
    /// the join cutoff once before emitting pills, and broadcasts centered system event pills.
    ///
    /// # Errors
    ///
    /// [`GroupInfoError::NotFound`], [`GroupInfoError::Refused`], [`GroupInfoError::Forbidden`],
    /// or [`GroupInfoError::Database`].
    pub async fn add_members(
        &self,
        room: RoomId,
        req: AddGroupMembersRequest,
    ) -> Result<GroupMemberMutationResponse, GroupInfoError> {
        let scopes = self.app.agent_turns().scopes();
        let Some(meta) = scopes.store().meta(room).await? else {
            return Err(GroupInfoError::NotFound("no such room"));
        };
        if meta.lifetime == ScopeLifetime::Direct {
            return Err(GroupInfoError::refused_coded(
                "Direct message rooms cannot have additional group members.",
                "direct_dm_not_group",
            ));
        }
        let requested = normalize_add_items(req)?;
        let (access, agents_map) = scopes.agent_space_access().await?;
        let space_kind = scopes
            .space_kind(meta.space)
            .await?
            .unwrap_or(SpaceKind::Shared);
        let before = scopes.materialize(room).await?;
        let planned =
            plan_member_additions(requested, &access, &agents_map, &meta, space_kind, &before)?;

        // Capture cutoff ONCE before any system event pill is appended.
        let cutoff = self
            .app
            .messages()
            .latest_page(room, 1)
            .await?
            .messages
            .last()
            .map(|m| m.id);
        let now = self.app.clock().now();
        let mut events = Vec::with_capacity(planned.len());
        let mut current_lead = self
            .app
            .rooms()
            .store()
            .get(room)
            .await?
            .and_then(|r| r.lead_agent_id);
        for (agent, is_guest, role, mode, is_lead, share) in planned {
            let entry = RosterEntry {
                agent: agent.id.clone(),
                mode,
                lane_policy: LanePolicy::PerChannel,
                role,
                share_past_messages: share,
                history_cutoff_message_id: cutoff,
                added_by: Some(OWNER_USER.to_owned()),
                added_at: now,
            };
            scopes.store().put_agent(room, &entry).await?;
            if share {
                self.app.agent_turns().reset_cursor(room, &agent.id).await?;
            } else {
                self.app
                    .agent_turns()
                    .joined_at_cutoff(room, &agent.id, cutoff)
                    .await?;
            }
            let text = format_member_added_pill(&agent.name, is_guest, share);
            let event = self
                .emit_group_event(
                    room,
                    GroupEventBlock {
                        kind: GroupEventKind::MemberAdded,
                        text,
                        agent_id: Some(ConfiguredAgentId::new(agent.id.as_str())),
                        agent_name: Some(agent.name.clone()),
                        is_guest,
                        mode: Some(agent_mode_to_api(mode)),
                        previous_mode: None,
                        is_lead: Some(is_lead),
                        share_past_messages: Some(share),
                        brief_version: None,
                        updated_by: None,
                    },
                )
                .await?;
            events.push(event);
            if is_lead && current_lead.as_ref() != Some(&agent.id) {
                self.app
                    .rooms()
                    .store()
                    .set_lead_agent(room, Some(&agent.id))
                    .await
                    .map_err(|err| GroupInfoError::refused(err.to_string()))?;
                self.app.agent_turns().forget_room(room).await;
                current_lead = Some(agent.id.clone());
                events.push(
                    self.emit_lead_event(room, &agent.id, &agent.name, is_guest, true)
                        .await?,
                );
            }
        }
        self.app.live().notify_room_changed(room);
        let group = self.get_info(room).await?;
        self.app
            .sync()
            .publish_group_info(room, None, Some(group.clone()), None)
            .await;
        Ok(GroupMemberMutationResponse { group, events })
    }

    /// Updates a member's canonical `mode`, group `is_lead` flag, and/or `share_past_messages` in
    /// `room` and emits structured system event pills for each change.
    ///
    /// # Errors
    ///
    /// [`GroupInfoError::NotFound`], [`GroupInfoError::Refused`], or [`GroupInfoError::Database`].
    pub async fn update_member(
        &self,
        room: RoomId,
        raw_agent_id: &str,
        req: UpdateGroupMemberRequest,
    ) -> Result<GroupMemberMutationResponse, GroupInfoError> {
        let scopes = self.app.agent_turns().scopes();
        let Some(meta) = scopes.store().meta(room).await? else {
            return Err(GroupInfoError::NotFound("no such room"));
        };
        if meta.lifetime == ScopeLifetime::Direct {
            return Err(GroupInfoError::refused_coded(
                "Direct message rooms do not support group member participation settings.",
                "direct_dm_not_group",
            ));
        }
        if req.mode.is_none() && req.is_lead.is_none() && req.share_past_messages.is_none() {
            return Err(GroupInfoError::refused(
                "Specify mode, isLead, or sharePastMessages to update.",
            ));
        }
        let agent_id = AgentId::parse(raw_agent_id.trim())
            .map_err(|_| GroupInfoError::refused(format!("{raw_agent_id:?} is not an Agent")))?;
        let roster = scopes.materialize(room).await?;
        let Some(existing) = roster.into_iter().find(|entry| entry.agent == agent_id) else {
            return Err(GroupInfoError::NotFound(
                "agent is not a member of this group",
            ));
        };
        let agent_names = scopes.agent_names().await?;
        let agent_name = agent_names
            .get(&agent_id)
            .cloned()
            .unwrap_or_else(|| fallback_agent_name(&agent_id));

        let prev_mode = existing.mode;
        let next_mode = req.mode.map_or(prev_mode, agent_mode_from_api);
        let prev_share = existing.share_past_messages;
        let next_share = req.share_past_messages.unwrap_or(prev_share);
        let mut next_cutoff = existing.history_cutoff_message_id;
        if prev_share && !next_share && next_cutoff.is_none() {
            next_cutoff = self
                .app
                .messages()
                .latest_page(room, 1)
                .await?
                .messages
                .last()
                .map(|m| m.id);
        }
        let updated = RosterEntry {
            mode: next_mode,
            share_past_messages: next_share,
            history_cutoff_message_id: next_cutoff,
            ..existing
        };
        scopes.store().put_agent(room, &updated).await?;
        if !prev_share && next_share {
            self.app.agent_turns().reset_cursor(room, &agent_id).await?;
        } else if prev_share && !next_share {
            self.app
                .agent_turns()
                .joined_at_cutoff(room, &agent_id, next_cutoff)
                .await?;
        }

        let mut events = self
            .emit_member_update_events(
                room,
                &agent_id,
                &agent_name,
                updated.role.is_guest(),
                prev_mode,
                next_mode,
                prev_share,
                next_share,
            )
            .await?;
        if let Some(lead_event) = self
            .update_lead_if_requested(
                room,
                meta.lead_agent_id.as_ref(),
                &agent_id,
                &agent_name,
                updated.role.is_guest(),
                req.is_lead,
            )
            .await?
        {
            events.push(lead_event);
        }
        self.app.live().notify_room_changed(room);
        let group = self.get_info(room).await?;
        self.app
            .sync()
            .publish_group_info(room, None, Some(group.clone()), None)
            .await;
        Ok(GroupMemberMutationResponse { group, events })
    }

    async fn update_lead_if_requested(
        &self,
        room: RoomId,
        current_lead: Option<&AgentId>,
        agent_id: &AgentId,
        agent_name: &str,
        is_guest: bool,
        requested: Option<bool>,
    ) -> Result<Option<ChatMessage>, GroupInfoError> {
        let Some(want_lead) = requested else {
            return Ok(None);
        };
        if want_lead {
            validate_lead_agent_eligibility(true, true, true, is_guest)
                .map_err(GroupInfoError::refused)?;
        }
        let is_currently_lead = current_lead == Some(agent_id);
        if want_lead == is_currently_lead {
            return Ok(None);
        }
        let next_lead = want_lead.then_some(agent_id);
        self.app
            .rooms()
            .store()
            .set_lead_agent(room, next_lead)
            .await
            .map_err(|err| GroupInfoError::refused(err.to_string()))?;
        self.app.agent_turns().forget_room(room).await;
        self.emit_lead_event(room, agent_id, agent_name, is_guest, want_lead)
            .await
            .map(Some)
    }

    async fn emit_lead_event(
        &self,
        room: RoomId,
        agent_id: &AgentId,
        agent_name: &str,
        is_guest: bool,
        is_lead: bool,
    ) -> Result<ChatMessage, GroupInfoError> {
        self.emit_group_event(
            room,
            GroupEventBlock {
                kind: GroupEventKind::LeadChanged,
                text: format_lead_changed_pill(agent_name, is_lead),
                agent_id: Some(ConfiguredAgentId::new(agent_id.as_str())),
                agent_name: Some(agent_name.to_owned()),
                is_guest,
                mode: None,
                previous_mode: None,
                is_lead: Some(is_lead),
                share_past_messages: None,
                brief_version: None,
                updated_by: None,
            },
        )
        .await
    }

    pub(crate) async fn build_member_views(
        &self,
        snapshot: &crate::services::scopes::ScopeSnapshot,
        room: RoomId,
        lead_agent_id: Option<&AgentId>,
        space_names: &BTreeMap<SpaceId, String>,
        active_agents: &BTreeSet<String>,
    ) -> (Vec<GroupMemberView>, BTreeSet<String>) {
        let roster = snapshot.roster(room);
        let mut members = Vec::with_capacity(roster.len());
        let mut app_keys = BTreeSet::new();
        for entry in &roster {
            let record = snapshot.agents.get(&entry.agent);
            let name = record.map_or_else(
                || fallback_agent_name(&entry.agent),
                |agent| agent.name.clone(),
            );
            let home_space = record.map_or(SpaceId::PERSONAL, |agent| agent.home_space);
            let principal_kind = record.map_or(
                opensecond_core::agents::PrincipalKind::InternalSpecialist,
                |agent| agent.principal_kind,
            );
            let role = record.and_then(|agent| agent.role.clone());
            let availability = match record {
                Some(agent) => self.availability_for(agent, active_agents).await,
                None => CoreAvailability::Active,
            };
            collect_agent_app_keys(&self.app, &entry.agent, &mut app_keys).await;
            members.push(GroupMemberView {
                agent_id: ConfiguredAgentId::new(entry.agent.as_str()),
                name,
                role,
                avatar: None,
                mode: agent_mode_to_api(entry.mode),
                is_lead: lead_agent_id == Some(&entry.agent),
                scope_role: entry.role.as_str().to_owned(),
                is_guest: entry.role.is_guest(),
                share_past_messages: entry.share_past_messages,
                history_cutoff_message_id: entry.history_cutoff_message_id.map(message_to_api),
                home_space_id: home_space.get(),
                home_space_name: space_name_for(space_names, home_space),
                principal_kind: principal_kind_to_api(principal_kind),
                availability_status: availability_to_api(availability),
                joined_at: timestamp_to_api(entry.added_at),
            });
        }
        (members, app_keys)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "emits structured mode and history-sharing pills for one member update"
    )]
    async fn emit_member_update_events(
        &self,
        room: RoomId,
        agent_id: &AgentId,
        agent_name: &str,
        is_guest: bool,
        prev_mode: AgentMode,
        next_mode: AgentMode,
        prev_share: bool,
        next_share: bool,
    ) -> Result<Vec<ChatMessage>, GroupInfoError> {
        let mut events = Vec::new();
        if next_mode != prev_mode {
            events.push(
                self.emit_group_event(
                    room,
                    GroupEventBlock {
                        kind: GroupEventKind::ModeChanged,
                        text: format_mode_changed_pill(agent_name, next_mode),
                        agent_id: Some(ConfiguredAgentId::new(agent_id.as_str())),
                        agent_name: Some(agent_name.to_owned()),
                        is_guest,
                        mode: Some(agent_mode_to_api(next_mode)),
                        previous_mode: Some(agent_mode_to_api(prev_mode)),
                        is_lead: None,
                        share_past_messages: None,
                        brief_version: None,
                        updated_by: None,
                    },
                )
                .await?,
            );
        }
        if next_share != prev_share {
            events.push(
                self.emit_group_event(
                    room,
                    GroupEventBlock {
                        kind: GroupEventKind::HistorySharingChanged,
                        text: format_history_sharing_changed_pill(agent_name, next_share),
                        agent_id: Some(ConfiguredAgentId::new(agent_id.as_str())),
                        agent_name: Some(agent_name.to_owned()),
                        is_guest,
                        mode: None,
                        previous_mode: None,
                        is_lead: None,
                        share_past_messages: Some(next_share),
                        brief_version: None,
                        updated_by: None,
                    },
                )
                .await?,
            );
        }
        Ok(events)
    }

    /// Removes `raw_agent_id` from `room`, clears its read cursor, and emits a `member_removed`
    /// system event pill.
    ///
    /// # Errors
    ///
    /// [`GroupInfoError::NotFound`], [`GroupInfoError::Refused`], or [`GroupInfoError::Database`].
    pub async fn remove_member(
        &self,
        room: RoomId,
        raw_agent_id: &str,
    ) -> Result<GroupMemberMutationResponse, GroupInfoError> {
        let scopes = self.app.agent_turns().scopes();
        let Some(meta) = scopes.store().meta(room).await? else {
            return Err(GroupInfoError::NotFound("no such room"));
        };
        if meta.lifetime == ScopeLifetime::Direct {
            return Err(GroupInfoError::refused_coded(
                "Direct message rooms do not allow removing the owning agent.",
                "direct_dm_not_group",
            ));
        }
        let agent_id = AgentId::parse(raw_agent_id.trim())
            .map_err(|_| GroupInfoError::refused(format!("{raw_agent_id:?} is not an Agent")))?;
        let roster = scopes.materialize(room).await?;
        let Some(existing) = roster.into_iter().find(|entry| entry.agent == agent_id) else {
            return Err(GroupInfoError::NotFound(
                "agent is not a member of this group",
            ));
        };
        let agent_names = scopes.agent_names().await?;
        let agent_name = agent_names
            .get(&agent_id)
            .cloned()
            .unwrap_or_else(|| fallback_agent_name(&agent_id));
        let (_, remove_seq) = scopes
            .store()
            .remove_agent_with_seq(room, &agent_id)
            .await?;
        self.app.agent_turns().reset_cursor(room, &agent_id).await?;
        self.app
            .execution_gate()
            .on_member_removed(room, &agent_id)
            .await;
        self.app.talk().cancel_agent_in_room(room, &agent_id);
        if meta.lead_agent_id.as_ref() == Some(&agent_id) {
            self.app
                .rooms()
                .store()
                .set_lead_agent(room, None)
                .await
                .map_err(|err| GroupInfoError::refused(err.to_string()))?;
            self.app.agent_turns().forget_room(room).await;
        }
        let event = self
            .emit_group_event(
                room,
                GroupEventBlock {
                    kind: GroupEventKind::MemberRemoved,
                    text: format_member_removed_pill(&agent_name),
                    agent_id: Some(ConfiguredAgentId::new(agent_id.as_str())),
                    agent_name: Some(agent_name),
                    is_guest: existing.role.is_guest(),
                    mode: None,
                    previous_mode: None,
                    is_lead: None,
                    share_past_messages: None,
                    brief_version: None,
                    updated_by: None,
                },
            )
            .await?;
        self.app.live().notify_room_changed(room);
        let group = self.get_info(room).await?;
        self.app
            .sync()
            .publish_group_info(
                room,
                remove_seq,
                Some(group.clone()),
                Some(agent_id.as_str().to_owned()),
            )
            .await;
        Ok(GroupMemberMutationResponse {
            group,
            events: vec![event],
        })
    }

    /// Emits a `brief_updated` system event pill after `group_brief` changes on `room`.
    ///
    /// # Errors
    ///
    /// [`GroupInfoError::Database`] or [`GroupInfoError::Refused`].
    pub async fn emit_brief_updated_event(
        &self,
        room: RoomId,
        version: i32,
        updated_by: Option<&str>,
        cleared: bool,
    ) -> Result<ChatMessage, GroupInfoError> {
        let brief_version = u32::try_from(version.max(0)).unwrap_or(0);
        let actor = updated_by.unwrap_or(OWNER_USER);
        let event = self
            .emit_group_event(
                room,
                GroupEventBlock {
                    kind: GroupEventKind::BriefUpdated,
                    text: format_brief_updated_pill(actor, cleared, brief_version),
                    agent_id: None,
                    agent_name: None,
                    is_guest: false,
                    mode: None,
                    previous_mode: None,
                    is_lead: None,
                    share_past_messages: None,
                    brief_version: Some(brief_version),
                    updated_by: Some(actor.to_owned()),
                },
            )
            .await?;
        self.app.live().notify_room_changed(room);
        Ok(event)
    }

    /// Emits a `lead_changed` pill when `lead_agent_id` changes via `PATCH /api/rooms/{id}`.
    ///
    /// # Errors
    ///
    /// [`GroupInfoError::Database`] or [`GroupInfoError::Refused`].
    pub async fn emit_lead_changed_from_patch(
        &self,
        room: RoomId,
        prev: Option<&AgentId>,
        next: Option<&AgentId>,
    ) -> Result<Option<ChatMessage>, GroupInfoError> {
        if prev == next {
            return Ok(None);
        }
        let scopes = self.app.agent_turns().scopes();
        let names = scopes.agent_names().await?;
        let (target, is_lead) = match next {
            Some(id) => (id, true),
            None => match prev {
                Some(id) => (id, false),
                None => return Ok(None),
            },
        };
        let agent_name = names
            .get(target)
            .cloned()
            .unwrap_or_else(|| fallback_agent_name(target));
        let event = self
            .emit_lead_event(room, target, &agent_name, false, is_lead)
            .await?;
        self.app.live().notify_room_changed(room);
        Ok(Some(event))
    }

    /// Executes a recall search scoped strictly to what `agent_id` may read while operating
    /// inside `room` (cross-Space Guests see ONLY their own `agent-<id>` facts and post-cutoff
    /// messages inside `room`; zero host-Space memory or sibling-channel leakage; removed or
    /// non-member actors fail closed with `membership_revoked`).
    ///
    /// # Errors
    ///
    /// [`GroupInfoError::NotFound`], [`GroupInfoError::Refused`], or [`GroupInfoError::Database`].
    pub async fn recall_for_agent(
        &self,
        room: RoomId,
        agent_id: &AgentId,
        query: &str,
        limit: usize,
        requested: &RecallFilter,
    ) -> Result<RecallFound, GroupInfoError> {
        let scopes = self.app.agent_turns().scopes();
        if scopes.store().meta(room).await?.is_none() {
            return Err(GroupInfoError::NotFound("no such room"));
        }
        let scope = scopes.readable_scope(room, agent_id).await?;
        if scope.is_denied() {
            return Err(GroupInfoError::refused_coded(
                "membership revoked or access denied for this room",
                "membership_revoked",
            ));
        }
        let recall = self
            .app
            .recall()
            .ok_or_else(|| GroupInfoError::refused("Memory plugin is not available."))?;
        recall
            .search(query, limit, requested, &scope)
            .await
            .map_err(|err| GroupInfoError::refused(err.to_string()))
    }

    /// Returns grouped `@mention` candidates for `room` (`in_group` vs `can_add`), delegating
    /// membership and cross-Space classification to `resolve_mention_target`.
    ///
    /// # Errors
    ///
    /// [`GroupInfoError::NotFound`] or [`GroupInfoError::Database`].
    pub async fn mention_candidates(
        &self,
        room: RoomId,
        query: Option<&str>,
    ) -> Result<MentionCandidatesResponse, GroupInfoError> {
        let scopes = self.app.agent_turns().scopes();
        let snapshot = scopes.snapshot().await?;
        let Some(meta) = snapshot.metas.get(&room) else {
            return Err(GroupInfoError::NotFound("no such room"));
        };
        let (access, _) = scopes.agent_space_access().await?;
        let space_kind = scopes
            .space_kind(meta.space)
            .await?
            .unwrap_or(SpaceKind::Shared);
        let space_names = scopes.space_names().await?;
        let space_name = space_name_for(&space_names, meta.space);
        let active_agents = self.app.live().active_agent_ids();
        let in_group_map: BTreeMap<AgentId, RosterEntry> = snapshot
            .roster(room)
            .into_iter()
            .map(|entry| (entry.agent.clone(), entry))
            .collect();

        let mut rows = Vec::new();
        for agent in snapshot.agents.values() {
            let existing = in_group_map.get(&agent.id);
            let (in_group, is_guest) = match classify_group_candidate(
                &access,
                agent,
                meta,
                space_kind,
                existing.map(|entry| entry.role),
            ) {
                GroupCandidateMembership::Ineligible => continue,
                GroupCandidateMembership::InGroup { is_guest } => (true, is_guest),
                GroupCandidateMembership::CanAdd {
                    is_cross_space_guest,
                } => (false, is_cross_space_guest),
            };
            let mode = existing.map_or_else(default_group_member_mode, |entry| entry.mode);
            let is_lead = meta.lead_agent_id.as_ref() == Some(&agent.id);
            let availability = self.availability_for(agent, &active_agents).await;
            rows.push(CandidateRow {
                in_group,
                mode,
                is_lead,
                dto: MentionCandidate {
                    agent_id: ConfiguredAgentId::new(agent.id.as_str()),
                    name: agent.name.clone(),
                    role: agent.role.clone(),
                    avatar: None,
                    home_space_id: agent.home_space.get(),
                    home_space_name: space_name_for(&space_names, agent.home_space),
                    is_cross_space_guest: is_guest,
                    principal_kind: principal_kind_to_api(agent.principal_kind),
                    mode: agent_mode_to_api(mode),
                    is_lead,
                    default_share_past_messages: default_share_past_messages(is_guest),
                    availability_status: availability_to_api(availability),
                },
            });
        }

        let (in_group, can_add) = filter_and_partition_mention_candidates(query, rows);
        Ok(MentionCandidatesResponse {
            room: room_to_api(room),
            space_id: meta.space.get(),
            space_name,
            in_group: in_group.into_iter().map(|r| r.dto).collect(),
            can_add: can_add.into_iter().map(|r| r.dto).collect(),
        })
    }

    pub(crate) async fn availability_for(
        &self,
        agent: &Agent,
        active_agents: &BTreeSet<String>,
    ) -> CoreAvailability {
        if !agent.enabled {
            return CoreAvailability::Offline;
        }
        let running_threads = self
            .app
            .delegation()
            .store()
            .running_count_for_agent(&agent.id)
            .await
            .map_or(0, saturating_u32);
        let hard_brake = self
            .app
            .budget_ledger()
            .snapshot(&agent.id, None)
            .await
            .ok()
            .and_then(|snap| {
                snap.agent_limit_cents
                    .map(|limit| snap.agent_spent_cents >= limit)
            })
            .unwrap_or(false);
        derive_agent_availability(
            agent.enabled,
            active_agents.contains(agent.id.as_str()),
            running_threads,
            agent.escalation_note.is_some() || hard_brake,
        )
    }

    async fn emit_group_event(
        &self,
        room: RoomId,
        block: GroupEventBlock,
    ) -> Result<ChatMessage, GroupInfoError> {
        let now = self.app.clock().now();
        let stored = self
            .app
            .messages()
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text: block.text.clone(),
                    reply_to: None,
                },
                now,
            )
            .await?;
        let msg_block = MessageBlock::GroupEvent(Box::new(block));
        message_blocks::keep(
            self.app.talk().blocks(),
            stored.id,
            std::slice::from_ref(&msg_block),
            now,
        )
        .await?;
        let mut lines = chat_lines(
            std::slice::from_ref(&stored),
            &[],
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeSet::new(),
            now,
        );
        let mut chat_msg = lines
            .pop()
            .ok_or_else(|| GroupInfoError::refused("could not build group event message"))?;
        chat_msg.blocks = vec![msg_block];
        let seq = self
            .app
            .sync()
            .publish_message(room, None, &stored, &chat_msg, None, None)
            .await;
        self.app.live().push_message_with_sync(
            room,
            None,
            chat_msg.clone(),
            Some(seq),
            stored.client_id,
            stored.author_is_guest,
        );
        Ok(chat_msg)
    }
}

struct CandidateRow {
    in_group: bool,
    mode: AgentMode,
    is_lead: bool,
    dto: MentionCandidate,
}

impl MentionCandidateItem for CandidateRow {
    fn agent_id(&self) -> &str {
        self.dto.agent_id.as_str()
    }

    fn display_name(&self) -> &str {
        &self.dto.name
    }

    fn role_label(&self) -> Option<&str> {
        self.dto.role.as_deref()
    }

    fn home_space_name(&self) -> &str {
        &self.dto.home_space_name
    }

    fn in_group(&self) -> bool {
        self.in_group
    }

    fn is_cross_space_guest(&self) -> bool {
        self.dto.is_cross_space_guest
    }

    fn mode(&self) -> AgentMode {
        self.mode
    }

    fn is_lead(&self) -> bool {
        self.is_lead
    }
}

type PlannedAddition = (
    Agent,
    bool,
    opensecond_core::scope::ScopeRole,
    AgentMode,
    bool,
    bool,
);

fn plan_member_additions(
    requested: Vec<opensecond_api::scopes::AddGroupMemberItem>,
    access: &opensecond_core::rebac::SpaceAccess,
    agents_map: &BTreeMap<AgentId, Agent>,
    meta: &opensecond_core::scope::ScopeMeta,
    space_kind: SpaceKind,
    before: &[RosterEntry],
) -> Result<Vec<PlannedAddition>, GroupInfoError> {
    let existing_ids: BTreeSet<&AgentId> = before.iter().map(|e| &e.agent).collect();
    let mut planned = Vec::with_capacity(requested.len());
    let mut seen = BTreeSet::new();
    for item in requested {
        let agent_id = AgentId::parse(item.agent_id.as_str().trim())
            .map_err(|_| GroupInfoError::refused(format!("{:?} is not an Agent", item.agent_id)))?;
        if !seen.insert(agent_id.clone()) {
            return Err(GroupInfoError::refused_coded(
                format!("Agent {agent_id} appears more than once in this request."),
                "duplicate_agent",
            ));
        }
        let agent = agents_map
            .get(&agent_id)
            .ok_or_else(|| GroupInfoError::refused(format!("there is no Agent {agent_id}")))?;
        if !agent.enabled {
            return Err(GroupInfoError::refused_coded(
                format!("Agent {agent_id} is disabled."),
                "agent_disabled",
            ));
        }
        if existing_ids.contains(&agent_id) {
            return Err(GroupInfoError::refused_coded(
                format!("Agent {agent_id} is already in this group."),
                "already_member",
            ));
        }
        let is_guest = match classify_group_candidate(access, agent, meta, space_kind, None) {
            GroupCandidateMembership::CanAdd {
                is_cross_space_guest,
            } => is_cross_space_guest,
            GroupCandidateMembership::InGroup { is_guest } => is_guest,
            GroupCandidateMembership::Ineligible => {
                return Err(GroupInfoError::refused_coded(
                    format!("Agent {agent_id} is disabled."),
                    "agent_disabled",
                ));
            }
        };
        let role = role_for_group_join(meta.lifetime, is_guest);
        check_agent_roster_membership(access, agent, meta, space_kind, role)
            .map_err(|refusal| GroupInfoError::from_refusal(&refusal))?;
        let mode = item
            .mode
            .map_or_else(default_group_member_mode, agent_mode_from_api);
        let is_lead = item.is_lead.unwrap_or(false);
        if is_lead {
            validate_lead_agent_eligibility(true, true, true, is_guest)
                .map_err(GroupInfoError::refused)?;
        }
        let share = item
            .share_past_messages
            .unwrap_or_else(|| default_share_past_messages(is_guest));
        planned.push((agent.clone(), is_guest, role, mode, is_lead, share));
    }
    Ok(planned)
}

async fn collect_space_connection_keys(app: &AppState, space: SpaceId, out: &mut BTreeSet<String>) {
    if let Some(connections) = app.connections()
        && let Ok(views) = connections
            .list(&ConnectionsQuery {
                space: Some(space.get()),
                kind: None,
            })
            .await
    {
        for view in views.connections {
            if matches!(view.kind, ConnectionKind::App | ConnectionKind::Mcp)
                && view.state == ConnectionStatus::Connected
            {
                out.insert(format!("conn:{}", view.id));
            }
        }
    }
}

fn normalize_add_items(
    req: AddGroupMembersRequest,
) -> Result<Vec<opensecond_api::scopes::AddGroupMemberItem>, GroupInfoError> {
    let mut items = Vec::with_capacity(req.members.len() + usize::from(req.agent_id.is_some()));
    if let Some(agent_id) = req.agent_id {
        items.push(opensecond_api::scopes::AddGroupMemberItem {
            agent_id,
            mode: req.mode,
            is_lead: req.is_lead,
            share_past_messages: req.share_past_messages,
        });
    }
    items.extend(req.members);
    if items.is_empty() {
        return Err(GroupInfoError::refused(
            "Specify agentId or at least one entry in members.",
        ));
    }
    Ok(items)
}

async fn collect_agent_app_keys(app: &AppState, agent_id: &AgentId, out: &mut BTreeSet<String>) {
    let store = app.agents().store();
    if let Ok(tools) = store.tools(agent_id).await {
        for tool in tools {
            match tool {
                opensecond_core::agents::AgentTool::Server { name } => {
                    out.insert(format!("tool:{name}"));
                }
                opensecond_core::agents::AgentTool::Mcp { name, .. } => {
                    out.insert(format!("mcp:{name}"));
                }
            }
        }
    }
    if let Ok(channels) = store.channels(agent_id).await {
        for channel in channels {
            out.insert(format!(
                "chan:{}:{}",
                channel.kind.as_str(),
                channel.address
            ));
        }
    }
}

pub(crate) const fn agent_mode_from_api(mode: ApiAgentMode) -> AgentMode {
    match mode {
        ApiAgentMode::Active => AgentMode::Active,
        ApiAgentMode::Listen => AgentMode::Listen,
        ApiAgentMode::Mention => AgentMode::Mention,
    }
}

pub(crate) const fn availability_to_api(
    status: CoreAvailability,
) -> opensecond_api::agents::AgentAvailabilityStatus {
    match status {
        CoreAvailability::Active => opensecond_api::agents::AgentAvailabilityStatus::Active,
        CoreAvailability::Busy => opensecond_api::agents::AgentAvailabilityStatus::Busy,
        CoreAvailability::Idle => opensecond_api::agents::AgentAvailabilityStatus::Idle,
        CoreAvailability::Offline => opensecond_api::agents::AgentAvailabilityStatus::Offline,
    }
}

pub(crate) fn space_name_for(space_names: &BTreeMap<SpaceId, String>, space: SpaceId) -> String {
    space_names.get(&space).cloned().unwrap_or_else(|| {
        if space == SpaceId::PERSONAL {
            "Personal".to_owned()
        } else {
            format!("Space {}", space.get())
        }
    })
}

pub(crate) fn fallback_agent_name(agent_id: &AgentId) -> String {
    if agent_id.is_main() {
        "Main".to_owned()
    } else {
        agent_id.as_str().to_owned()
    }
}

pub(crate) fn saturating_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}
