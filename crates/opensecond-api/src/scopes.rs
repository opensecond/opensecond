//! Scopes (ADR 0045): a room as a Channel (`#` public or `🔒` private), a Thread or a Task, with
//! its Space, its Agents and their modes, whether the person starred it, and the people from
//! outside its Space let into it. Every field these add to a room's line is optional, so an
//! older app reads a Channel as a room.

use serde::{Deserialize, Serialize};

use crate::agents::{AgentAvailabilityStatus, AgentPrincipalKind};
use crate::chat::ChatMessage;
use crate::ids::{ConfiguredAgentId, MessageId, RoomId, TaskId};
use crate::room_notifications::RoomNotificationPage;
use crate::time::Timestamp;

/// Canonical per-member turn-taking mode in a Scope (`active`, `listen` (Smart), or `mention`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AgentMode {
    /// Responds on every new message from a person or event.
    Active,
    /// Smart mode: listens quietly and joins when relevant or `@mention`ed.
    #[default]
    #[serde(alias = "smart")]
    Listen,
    /// Responds only when explicitly `@mention`ed (or owning the task).
    #[serde(alias = "mention_only")]
    Mention,
}

/// One Agent in a Scope's roster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScopeAgent {
    /// The Agent's id (`main` for the owner's assistant).
    pub agent: String,
    /// Its name, as the apps show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// When it answers: `active`, `listen` or `mention`.
    pub mode: String,
    /// Whether this Agent is the designated group Lead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_lead: Option<bool>,
    /// Its session: `per_channel`, or `per_agent` (one across the Space's public Channels).
    pub lane_policy: String,
    /// `member`, `thread_guest`, or `channel_guest`.
    pub role: String,
    /// Whether this member may read messages sent before joining.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_past_messages: Option<bool>,
    /// Whether this member is a cross-Space or bounded-thread Guest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_guest: Option<bool>,
    /// The Agent's owning Space id when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_space: Option<i64>,
    /// The Agent's owning Space display name when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_space_name: Option<String>,
    /// When this Agent joined the Scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joined_at: Option<Timestamp>,
    /// The Agent's principal classification when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_kind: Option<AgentPrincipalKind>,
}

/// A person from outside a Space, let into one of its Scopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ExternalConnection {
    /// Its id.
    pub id: i64,
    /// The Scope they are in.
    pub room: RoomId,
    /// How to reach them.
    pub address: String,
    /// Their name, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `member` (of a Channel) or `thread_guest` (of one Thread or Task).
    pub role: String,
    /// When they were let in.
    pub created_at: Timestamp,
}

/// A room as a Scope (`GET /api/rooms/{id}/scope`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScopeView {
    /// The room.
    pub room: RoomId,
    /// Its name.
    pub name: String,
    /// Its Space (`1`: the Personal Space).
    pub space: i64,
    /// Its Space display name when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_name: Option<String>,
    /// Editable group brief injected into every participating agent's context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_brief: Option<String>,
    /// Monotonic version counter incremented on each group brief update.
    #[serde(default)]
    pub group_brief_version: u32,
    /// Author id of the last group brief update, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_brief_updated_by: Option<String>,
    /// Optional designated group Lead agent id (separate from per-member mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_agent_id: Option<ConfiguredAgentId>,
    /// `public` (`#`) or `private` (`🔒`).
    pub visibility: String,
    /// `ongoing` (a Channel), `direct` (a private 1:1 Agent DM), or `bounded` (a Thread or a Task).
    pub kind: String,
    /// The task whose Scope it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    /// Its parent room (a Channel's is Main in storage; a Thread's or Task's is its Scope).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<RoomId>,
    /// Whether the person starred it.
    pub starred: bool,
    /// Its Agents and their modes.
    pub agents: Vec<ScopeAgent>,
    /// The people from outside its Space let into it.
    pub external_connections: Vec<ExternalConnection>,
}

/// One Agent to put in a roster, with its mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RosterAgent {
    /// The Agent's id.
    pub agent: String,
    /// `active`, `listen` or `mention`; `active` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// `per_channel` or `per_agent`; `per_channel` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane_policy: Option<String>,
    /// `member` (default) or `thread_guest` (for bounded Threads and Tasks only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

/// `POST /api/channels`: a new Channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NewChannel {
    /// Its name.
    pub name: String,
    /// Owning Space id; `1` (Personal Space) when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<i64>,
    /// `public` or `private`; private when left out (the Personal Space's default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
    /// The Agents to put in it, each with its mode; the owner's assistant (`active`) when
    /// left out.
    #[serde(default)]
    pub agents: Vec<RosterAgent>,
}

/// `PUT /api/rooms/{id}/agents`: the whole roster, replacing the one there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RosterChange {
    /// The Agents, each with its mode.
    pub agents: Vec<RosterAgent>,
    /// `public` or `private`, to change the Channel's too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
}

/// `POST /api/rooms/{id}/external`: let someone from outside the Space in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NewExternalConnection {
    /// How to reach them (an address or a handle).
    pub address: String,
    /// Their name, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `thread_guest` (the default, for a Thread or a Task) or `member` (of a Channel).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

/// `POST /api/rooms/{id}/guests`: invite an Agent into a bounded Thread or Task as an isolated
/// `thread_guest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NewThreadGuest {
    /// The Agent's id.
    pub agent: String,
    /// `active`, `listen` or `mention`; `mention` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

/// Summary counts displayed in the Group Info quick-action row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GroupInfoCounts {
    /// Bounded Threads nested under this group channel.
    pub threads: u32,
    /// Unique apps and tools available across group members / Space connections.
    pub apps_tools: u32,
    /// Shared media and files attached in this group channel.
    pub media: u32,
    /// Pinned messages in this group channel.
    pub pinned: u32,
}

/// One agent member entry in [`GroupInfoResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GroupMemberView {
    /// The Agent's id.
    pub agent_id: ConfiguredAgentId,
    /// Display name.
    pub name: String,
    /// Optional concise role subtitle (e.g. `"Architect"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Optional avatar identifier or URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    /// Canonical turn-taking mode (`active`, `listen` (Smart), or `mention`).
    pub mode: AgentMode,
    /// Whether this member is the designated group Lead.
    #[serde(default)]
    pub is_lead: bool,
    /// Scope roster role (`member`, `channel_guest`, or `thread_guest`).
    pub scope_role: String,
    /// Whether this member is an isolated cross-Space or bounded-thread Guest.
    pub is_guest: bool,
    /// Whether this member may read messages sent before joining.
    pub share_past_messages: bool,
    /// Captured join cutoff message id enforced when `sharePastMessages` is `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_cutoff_message_id: Option<MessageId>,
    /// Owning Space id of this Agent.
    pub home_space_id: i64,
    /// Owning Space display name of this Agent.
    pub home_space_name: String,
    /// Principal classification (`internal_specialist` or `external_principal`).
    pub principal_kind: AgentPrincipalKind,
    /// Live availability status.
    pub availability_status: AgentAvailabilityStatus,
    /// When the member joined this group.
    pub joined_at: Timestamp,
}

/// `GET /api/rooms/{id}/info`: complete Group Info payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GroupInfoResponse {
    /// The group channel room id.
    pub room: RoomId,
    /// Group display name.
    pub name: String,
    /// Owning Space id (`1`: Personal Space).
    pub space_id: i64,
    /// Owning Space display name (never hard-coded).
    pub space_name: String,
    /// `public` (`#`) or `private` (`🔒`).
    pub visibility: String,
    /// `ongoing`, `direct`, or `bounded`.
    pub kind: String,
    /// Whether the room is archived.
    pub archived: bool,
    /// Whether the room is starred by the owner.
    pub starred: bool,
    /// Editable group brief injected into every participating agent's context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_brief: Option<String>,
    /// Monotonic version counter incremented on each group brief update.
    #[serde(default)]
    pub group_brief_version: u32,
    /// Author id of the last group brief update, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_brief_updated_by: Option<String>,
    /// Optional designated group Lead agent id (separate from per-member mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_agent_id: Option<ConfiguredAgentId>,
    /// Total member count including the owner (`1 + agentCount + external_connections.len()`).
    pub member_count: u32,
    /// Count of agent members in the group.
    pub agent_count: u32,
    /// Count of Guest agent members in the group.
    pub guest_count: u32,
    /// Agent members with participation mode, history sharing, and home Space metadata.
    pub members: Vec<GroupMemberView>,
    /// Current room notification preferences and effective delivery mode.
    pub notifications: RoomNotificationPage,
    /// Convenience boolean indicating whether notifications are currently muted.
    pub muted: bool,
    /// Counts for threads, apps/tools, media, and pinned items.
    pub counts: GroupInfoCounts,
    /// External people invited into this Scope.
    #[serde(default)]
    pub external_connections: Vec<ExternalConnection>,
}

/// One member entry in [`AddGroupMembersRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AddGroupMemberItem {
    /// Agent id to add.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub agent_id: ConfiguredAgentId,
    /// Initial canonical mode (`listen` / Smart by default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub mode: Option<AgentMode>,
    /// Whether to designate this member as the group Lead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub is_lead: Option<bool>,
    /// Whether past messages are shared (`true` for same-Space agents, `false` for Guests when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub share_past_messages: Option<bool>,
}

/// `POST /api/rooms/{id}/members`: add one or more agents (same-Space or cross-Space Guest).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AddGroupMembersRequest {
    /// Convenience single agent id when adding one member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub agent_id: Option<ConfiguredAgentId>,
    /// Initial canonical mode for `agentId` (`listen` / Smart by default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub mode: Option<AgentMode>,
    /// Whether to designate `agentId` as the group Lead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub is_lead: Option<bool>,
    /// Past-history sharing setting for `agentId`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub share_past_messages: Option<bool>,
    /// Batch of members to add in one call.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(length(max = 50), dive))]
    pub members: Vec<AddGroupMemberItem>,
}

/// `PATCH /api/rooms/{id}/members/{agent_id}`: update mode, lead flag, and/or history sharing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct UpdateGroupMemberRequest {
    /// Updated canonical turn-taking mode (`active`, `listen` (Smart), or `mention`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub mode: Option<AgentMode>,
    /// Set `true` to make this member the group Lead, or `false` to clear it when it is Lead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub is_lead: Option<bool>,
    /// Updated past-history sharing setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub share_past_messages: Option<bool>,
}

/// Response returned after adding, updating, or removing group members.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GroupMemberMutationResponse {
    /// Updated Group Info payload.
    pub group: GroupInfoResponse,
    /// Structured centered system event pill messages appended to the group timeline.
    #[serde(default)]
    pub events: Vec<ChatMessage>,
}

/// Query parameters for `GET /api/rooms/{id}/mention-candidates`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::ToSchema, utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
pub struct MentionCandidatesQuery {
    /// Optional case-insensitive filter matching agent id, name, role, or home Space name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
}

/// One `@mention` candidate returned for a group channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MentionCandidate {
    /// The Agent's id.
    pub agent_id: ConfiguredAgentId,
    /// Display name.
    pub name: String,
    /// Optional concise role subtitle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Optional avatar identifier or URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    /// Owning Space id.
    pub home_space_id: i64,
    /// Owning Space display name.
    pub home_space_name: String,
    /// Whether adding this agent would join it as an isolated cross-Space Guest.
    pub is_cross_space_guest: bool,
    /// Principal classification.
    pub principal_kind: AgentPrincipalKind,
    /// Current canonical mode (for `inGroup`) or default mode on join (`listen` / Smart).
    pub mode: AgentMode,
    /// Whether this candidate is the designated group Lead.
    #[serde(default)]
    pub is_lead: bool,
    /// Default past-history sharing toggle when adding this agent (`true` same-Space, `false` Guest).
    pub default_share_past_messages: bool,
    /// Live availability status.
    pub availability_status: AgentAvailabilityStatus,
}

/// `GET /api/rooms/{id}/mention-candidates`: grouped `@mention` suggestions for 1-tap add.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MentionCandidatesResponse {
    /// The group channel room id.
    pub room: RoomId,
    /// Owning Space id.
    pub space_id: i64,
    /// Owning Space display name.
    pub space_name: String,
    /// Agents already participating in this group.
    pub in_group: Vec<MentionCandidate>,
    /// Agents not yet in this group that may be added with 1 tap.
    pub can_add: Vec<MentionCandidate>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_mode_and_member_dtos_round_trip() {
        assert_eq!(
            serde_json::to_string(&AgentMode::Active).unwrap(),
            "\"active\""
        );
        assert_eq!(
            serde_json::to_string(&AgentMode::Listen).unwrap(),
            "\"listen\""
        );
        assert_eq!(
            serde_json::to_string(&AgentMode::Mention).unwrap(),
            "\"mention\""
        );
        assert_eq!(
            serde_json::from_str::<AgentMode>("\"smart\"").unwrap(),
            AgentMode::Listen
        );
        assert_eq!(
            serde_json::from_str::<AgentMode>("\"mention_only\"").unwrap(),
            AgentMode::Mention
        );
        assert!(serde_json::from_str::<AgentMode>("\"lead\"").is_err());

        let parsed: UpdateGroupMemberRequest = serde_json::from_value(serde_json::json!({
            "mode": "smart",
            "isLead": true,
            "sharePastMessages": false
        }))
        .unwrap();
        assert_eq!(parsed.mode, Some(AgentMode::Listen));
        assert_eq!(parsed.is_lead, Some(true));
        assert_eq!(parsed.share_past_messages, Some(false));
        assert_eq!(
            serde_json::from_value::<UpdateGroupMemberRequest>(
                serde_json::to_value(&parsed).unwrap()
            )
            .unwrap(),
            parsed
        );
    }
}
