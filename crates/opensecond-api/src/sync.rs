//! Cursor-based delta sync (`GET /api/sync`) and typed SSE `v=5` entity event contracts.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::agents::{AgentAvailabilityStatus, AgentPrincipalKind, AgentRow};
use crate::approvals::Approval;
use crate::canonical_threads::ThreadSummary;
use crate::chat::ChatMessage;
use crate::ids::{ApprovalId, ConfiguredAgentId, RoomId};
use crate::room_context::RoomContextUsage;
use crate::room_notifications::{NotificationMode, RoomNotificationPrefs};
use crate::rooms::RoomRow;
use crate::scopes::{AgentMode, GroupInfoResponse, GroupMemberView};
use crate::serde_util::is_false;
use crate::spaces::SpaceView;
use crate::time::Timestamp;

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if takes a reference"
)]
const fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

/// SSE `event:` name for Agent Info updates or deletions on `v=5` streams.
pub const AGENT_UPDATED_EVENT: &str = "agent_updated";
/// SSE `event:` name for room preview / metadata updates or deletions on `v=5` streams.
pub const ROOM_UPDATED_EVENT: &str = "room_updated";
/// SSE `event:` name for Group Info roster / brief mutations on `v=5` streams.
pub const GROUP_INFO_UPDATED_EVENT: &str = "group_info_updated";
/// SSE `event:` name for canonical Thread summary updates or deletions on `v=5` streams.
pub const THREAD_UPDATED_EVENT: &str = "thread_updated";
/// SSE `event:` name for approval updates or deletions on `v=5` streams.
pub const APPROVAL_UPDATED_EVENT: &str = "approval_updated";
/// SSE `event:` name for Space updates or deletions on `v=5` streams.
pub const SPACE_UPDATED_EVENT: &str = "space_updated";

/// Query parameters for `GET /api/sync`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::ToSchema, utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
pub struct SyncQuery {
    /// Last applied monotonic `sync_seq` (`0` or omitted requests a bootstrap snapshot).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    /// Optional comma-separated prioritized room IDs for `messagesByRoom` hydration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rooms: Option<String>,
    /// Optional maximum change rows returned per page (`1..=1000`, default `250`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    /// Optional narrowing agent id used to apply fail-closed `ReadableScope` projection.
    #[serde(default, alias = "as_agent", skip_serializing_if = "Option::is_none")]
    pub as_agent: Option<String>,
    /// Optional cap on messages hydrated per room during bootstrap (`0..=50`, default `50`).
    #[serde(
        default,
        alias = "messages_per_room",
        skip_serializing_if = "Option::is_none"
    )]
    pub messages_per_room: Option<usize>,
    /// Optional cap on rooms hydrated with messages during bootstrap (`0..=48`, default `48`).
    #[serde(
        default,
        alias = "rooms_limit",
        skip_serializing_if = "Option::is_none"
    )]
    pub rooms_limit: Option<usize>,
    /// When `true`, folds compact `agentSummaries`, `groupSummaries`, `roomContexts`,
    /// `pinnedCounts`, and `roomNotifications` into the response to avoid N+1 client fetches.
    #[serde(
        default,
        alias = "include_summaries",
        skip_serializing_if = "Option::is_none"
    )]
    pub include_summaries: Option<bool>,
}

/// Entity families emitted in delta sync tombstones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum SyncEntityKind {
    /// Space row.
    Space,
    /// Room / Channel / Thread row.
    Room,
    /// Agent row.
    Agent,
    /// Room roster member (`<room_id>:<agent_id>`).
    RoomMember,
    /// Chat message row.
    Message,
    /// Canonical Thread row.
    Thread,
    /// Approval row.
    Approval,
    /// Cached entity slice (`<kind>:<key>`).
    EntityCache,
}

/// Deletion tombstone inside a [`SyncResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SyncTombstone {
    /// Deleted entity family.
    pub entity_kind: SyncEntityKind,
    /// Deleted entity key string.
    pub entity_id: String,
    /// Associated room id, when scoped to a room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<RoomId>,
    /// Monotonic sequence number of the deletion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
}

/// Room membership row delivered inside a [`SyncResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SyncRoomMember {
    /// Room id owning this roster entry.
    pub room_id: RoomId,
    /// Full Group Info member view.
    pub member: GroupMemberView,
}

/// Generic cached entity slice delivered inside a [`SyncResponse`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SyncEntityEntry {
    /// Slice kind (`room_notifications`, `pinned_messages`, etc.).
    pub kind: String,
    /// Stable slice key within `kind`.
    pub entity_key: String,
    /// Optional associated room id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<RoomId>,
    /// Serialized slice payload.
    pub payload: serde_json::Value,
    /// Optional weak `ETag` for this slice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    /// Monotonic sequence number when this slice changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_seq: Option<u64>,
    /// Optional expiry timestamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

/// Chat message enriched with optional optimistic `clientId` and guest authorship provenance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SyncMessage {
    /// Base chat message fields flattened onto the JSON object.
    #[serde(flatten)]
    pub message: ChatMessage,
    /// Optional client-supplied idempotency key for optimistic outbox reconciliation.
    #[serde(default, alias = "client_id", skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Whether the message was authored by a cross-Space or bounded-thread Guest.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_guest_authored: bool,
}

/// Compact non-secret summary of a visible agent folded into `GET /api/sync?includeSummaries=true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SyncAgentSummary {
    /// Agent id.
    pub agent_id: ConfiguredAgentId,
    /// Display name.
    pub name: String,
    /// Optional concise role subtitle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Whether the agent is enabled.
    pub enabled: bool,
    /// Live availability status.
    pub availability_status: AgentAvailabilityStatus,
    /// Security principal classification.
    pub principal_kind: AgentPrincipalKind,
    /// Owning Space id.
    pub home_space_id: i64,
    /// Human-readable model/compute label (no secrets or credentials).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_label: Option<String>,
    /// Deduplicated non-secret capability tags (`tool:<name>`, `mcp:<name>`, `channel:<kind>`, `worker_shell`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    /// Number of pending approval requests for this agent.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub pending_approvals: u32,
    /// Default notification preference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification_mode: Option<NotificationMode>,
    /// Optional custom avatar slug or emoji for the unified list circle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    /// Optional accent color token or hex string for `@mention` tinting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Timestamp of the agent's most recent chat or thread activity (used for quiet-bot folding).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_active_at: Option<Timestamp>,
}

/// Compact member entry inside a [`SyncGroupSummary`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SyncGroupMemberSummary {
    /// Member agent id.
    pub agent_id: ConfiguredAgentId,
    /// Member display name.
    pub name: String,
    /// Optional concise role subtitle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Canonical turn-taking mode.
    pub mode: AgentMode,
    /// Whether this member is the designated group lead.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_lead: bool,
    /// Whether this member participates as an isolated guest.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_guest: bool,
    /// Live availability status.
    pub availability_status: AgentAvailabilityStatus,
}

/// Compact room/group summary folded into `GET /api/sync?includeSummaries=true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SyncGroupSummary {
    /// Visible room id.
    pub room_id: RoomId,
    /// Total member count including the owner.
    pub member_count: u32,
    /// Count of agent members in the room.
    pub agent_count: u32,
    /// Count of guest agent members in the room.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub guest_count: u32,
    /// Optional designated group lead agent id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_agent_id: Option<ConfiguredAgentId>,
    /// Truncated single-line preview of the group brief.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief_preview: Option<String>,
    /// Monotonic group brief version counter.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub brief_version: u32,
    /// Compact summaries for visible agent members in this room.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<SyncGroupMemberSummary>,
}

/// 1-RTT delta sync envelope returned by `GET /api/sync`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SyncResponse {
    /// Monotonic cursor after applying this envelope.
    pub seq: u64,
    /// `true` when the client cursor fell behind retention or ahead of head and must replace
    /// server-synced mirror rows (preserving local drafts and outbox).
    pub reset: bool,
    /// `true` when additional delta pages follow immediately.
    pub has_more: bool,
    /// Server wall-clock timestamp when the envelope was built.
    pub server_time: Timestamp,
    /// Server sync schema epoch string.
    pub server_schema_epoch: String,
    /// Created or updated Spaces.
    #[serde(default)]
    pub spaces: Vec<SpaceView>,
    /// Created or updated rooms.
    #[serde(default)]
    pub rooms: Vec<RoomRow>,
    /// Created or updated Agents.
    #[serde(default)]
    pub agents: Vec<AgentRow>,
    /// Created or updated room roster members.
    #[serde(default)]
    pub room_members: Vec<SyncRoomMember>,
    /// Messages keyed by decimal room id string.
    #[serde(default)]
    pub messages_by_room: BTreeMap<String, Vec<SyncMessage>>,
    /// Created or updated canonical Thread summaries.
    #[serde(default)]
    pub threads: Vec<ThreadSummary>,
    /// Created or updated approval requests.
    #[serde(default)]
    pub approvals: Vec<Approval>,
    /// Created or updated generic cached entity slices.
    #[serde(default)]
    pub entities: Vec<SyncEntityEntry>,
    /// Deletion tombstones to remove from local mirrors.
    #[serde(default)]
    pub tombstones: Vec<SyncTombstone>,
    /// Compact visible agent summaries populated when `includeSummaries=true`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agent_summaries: Vec<SyncAgentSummary>,
    /// Compact visible room/group summaries populated when `includeSummaries=true`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_summaries: Vec<SyncGroupSummary>,
    /// Compact per-room context usage keyed by decimal room id when `includeSummaries=true`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub room_contexts: BTreeMap<String, RoomContextUsage>,
    /// Per-room visible pinned message counts keyed by decimal room id when `includeSummaries=true`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pinned_counts: BTreeMap<String, u32>,
    /// Per-room notification preferences keyed by decimal room id when `includeSummaries=true`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub room_notifications: BTreeMap<String, RoomNotificationPrefs>,
}

/// Typed `event: agent_updated` SSE `v=5` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentUpdatedEvent {
    /// Monotonic `sync_changes.seq`.
    pub seq: u64,
    /// Affected agent id.
    pub agent_id: String,
    /// `true` when the agent was deleted.
    #[serde(default, skip_serializing_if = "is_false")]
    pub deleted: bool,
    /// Updated agent summary row, when not deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentRow>,
}

/// Typed `event: room_updated` SSE `v=5` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RoomUpdatedEvent {
    /// Monotonic `sync_changes.seq`.
    pub seq: u64,
    /// Affected room id.
    pub room_id: RoomId,
    /// `true` when the room was permanently deleted.
    #[serde(default, skip_serializing_if = "is_false")]
    pub deleted: bool,
    /// Updated room row, when not deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<RoomRow>,
}

/// Typed `event: group_info_updated` SSE `v=5` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GroupInfoUpdatedEvent {
    /// Monotonic `sync_changes.seq`.
    pub seq: u64,
    /// Affected group room id.
    pub room_id: RoomId,
    /// Optional full Group Info snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_info: Option<GroupInfoResponse>,
    /// Optional complete updated member roster.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<GroupMemberView>>,
    /// Optional single added/updated member view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<GroupMemberView>,
    /// Set when a member was removed from the group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_agent_id: Option<String>,
}

/// Typed `event: thread_updated` SSE `v=5` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ThreadUpdatedEvent {
    /// Monotonic `sync_changes.seq`.
    pub seq: u64,
    /// Affected canonical thread room id.
    pub thread_id: RoomId,
    /// `true` when the thread was deleted.
    #[serde(default, skip_serializing_if = "is_false")]
    pub deleted: bool,
    /// Updated thread summary, when not deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<ThreadSummary>,
    /// Optional work-item mutation category (`status`, `evidence`, `check`, `assignment`, `relation`, `build`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_kind: Option<String>,
}

/// Typed `event: approval_updated` SSE `v=5` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ApprovalUpdatedEvent {
    /// Monotonic `sync_changes.seq`.
    pub seq: u64,
    /// Affected approval id.
    pub approval_id: ApprovalId,
    /// `true` when the approval was deleted.
    #[serde(default, skip_serializing_if = "is_false")]
    pub deleted: bool,
    /// Updated approval payload, when not deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
}

/// Typed `event: space_updated` SSE `v=5` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SpaceUpdatedEvent {
    /// Monotonic `sync_changes.seq`.
    pub seq: u64,
    /// Affected Space id.
    pub space_id: i64,
    /// `true` when the Space was deleted.
    #[serde(default, skip_serializing_if = "is_false")]
    pub deleted: bool,
    /// Updated Space view, when not deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<SpaceView>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_response_uses_wave2b_camel_case_contract() {
        let resp = SyncResponse {
            seq: 42,
            reset: false,
            has_more: true,
            server_time: Timestamp::new("2026-12-24T12:00:00.000Z"),
            server_schema_epoch: "v1".to_owned(),
            spaces: Vec::new(),
            rooms: Vec::new(),
            agents: Vec::new(),
            room_members: Vec::new(),
            messages_by_room: BTreeMap::new(),
            threads: Vec::new(),
            approvals: Vec::new(),
            entities: Vec::new(),
            tombstones: vec![SyncTombstone {
                entity_kind: SyncEntityKind::RoomMember,
                entity_id: "14:researcher".to_owned(),
                room_id: Some(RoomId::new(14)),
                seq: Some(41),
            }],
            agent_summaries: Vec::new(),
            group_summaries: Vec::new(),
            room_contexts: BTreeMap::new(),
            pinned_counts: BTreeMap::new(),
            room_notifications: BTreeMap::new(),
        };
        let wire = serde_json::to_value(&resp).unwrap();
        for key in [
            "seq",
            "reset",
            "hasMore",
            "serverTime",
            "serverSchemaEpoch",
            "spaces",
            "rooms",
            "agents",
            "roomMembers",
            "messagesByRoom",
            "threads",
            "approvals",
            "entities",
            "tombstones",
        ] {
            assert!(wire.get(key).is_some(), "missing key {key}");
        }
        for absent in [
            "agentSummaries",
            "groupSummaries",
            "roomContexts",
            "pinnedCounts",
            "roomNotifications",
        ] {
            assert!(
                wire.get(absent).is_none(),
                "expected empty summary field {absent} to be omitted"
            );
        }
        assert_eq!(wire["tombstones"][0]["entityKind"], "room_member");
        assert_eq!(wire["tombstones"][0]["entityId"], "14:researcher");
        assert_eq!(wire["tombstones"][0]["roomId"], 14);
        assert_eq!(wire["tombstones"][0]["seq"], 41);
        assert_eq!(serde_json::from_value::<SyncResponse>(wire).unwrap(), resp);
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "verifies SyncQuery aliases and all 5 folded summary fields in one round-trip test"
    )]
    fn sync_query_and_summary_fields_round_trip_in_camel_case() {
        let camel: SyncQuery = serde_json::from_value(serde_json::json!({
            "since": 5,
            "includeSummaries": true
        }))
        .unwrap();
        assert_eq!(camel.include_summaries, Some(true));
        let snake: SyncQuery = serde_json::from_value(serde_json::json!({
            "since": 5,
            "include_summaries": true
        }))
        .unwrap();
        assert_eq!(snake.include_summaries, Some(true));

        let mut room_contexts = BTreeMap::new();
        room_contexts.insert(
            "14".to_owned(),
            RoomContextUsage {
                used_tokens: 1_200,
                max_tokens: 200_000,
                percent: 1,
                input_tokens: None,
                cache_read_tokens: None,
                cache_write_tokens: None,
                model: Some("auto".to_owned()),
                estimated: false,
                compacted_at: None,
                updated_at: Timestamp::new("2026-12-25T12:00:00.000Z"),
            },
        );
        let mut pinned_counts = BTreeMap::new();
        pinned_counts.insert("14".to_owned(), 2);
        let mut room_notifications = BTreeMap::new();
        room_notifications.insert(
            "14".to_owned(),
            RoomNotificationPrefs {
                mode: NotificationMode::Muted,
                ..RoomNotificationPrefs::default()
            },
        );

        let resp = SyncResponse {
            seq: 10,
            reset: false,
            has_more: false,
            server_time: Timestamp::new("2026-12-25T12:00:00.000Z"),
            server_schema_epoch: "v1".to_owned(),
            spaces: Vec::new(),
            rooms: Vec::new(),
            agents: Vec::new(),
            room_members: Vec::new(),
            messages_by_room: BTreeMap::new(),
            threads: Vec::new(),
            approvals: Vec::new(),
            entities: Vec::new(),
            tombstones: Vec::new(),
            agent_summaries: vec![SyncAgentSummary {
                agent_id: ConfiguredAgentId::new("helper-1"),
                name: "Helper".to_owned(),
                role: Some("Analyst".to_owned()),
                enabled: true,
                availability_status: AgentAvailabilityStatus::Active,
                principal_kind: AgentPrincipalKind::InternalSpecialist,
                home_space_id: 1,
                model_label: Some("Auto".to_owned()),
                capabilities: vec!["tool:search".to_owned()],
                pending_approvals: 1,
                notification_mode: Some(NotificationMode::Important),
                avatar: None,
                accent: None,
                last_active_at: None,
            }],
            group_summaries: vec![SyncGroupSummary {
                room_id: RoomId::new(14),
                member_count: 2,
                agent_count: 1,
                guest_count: 0,
                lead_agent_id: Some(ConfiguredAgentId::new("helper-1")),
                brief_preview: Some("Shared workspace notes".to_owned()),
                brief_version: 3,
                members: vec![SyncGroupMemberSummary {
                    agent_id: ConfiguredAgentId::new("helper-1"),
                    name: "Helper".to_owned(),
                    role: Some("Analyst".to_owned()),
                    mode: AgentMode::Listen,
                    is_lead: true,
                    is_guest: false,
                    availability_status: AgentAvailabilityStatus::Active,
                }],
            }],
            room_contexts,
            pinned_counts,
            room_notifications,
        };
        let wire = serde_json::to_value(&resp).unwrap();
        assert_eq!(wire["agentSummaries"][0]["agentId"], "helper-1");
        assert_eq!(wire["agentSummaries"][0]["availabilityStatus"], "active");
        assert_eq!(wire["agentSummaries"][0]["homeSpaceId"], 1);
        assert_eq!(wire["agentSummaries"][0]["modelLabel"], "Auto");
        assert_eq!(wire["groupSummaries"][0]["roomId"], 14);
        assert_eq!(wire["groupSummaries"][0]["memberCount"], 2);
        assert_eq!(wire["groupSummaries"][0]["agentCount"], 1);
        assert_eq!(
            wire["groupSummaries"][0]["briefPreview"],
            "Shared workspace notes"
        );
        assert_eq!(wire["groupSummaries"][0]["members"][0]["isLead"], true);
        assert_eq!(wire["roomContexts"]["14"]["usedTokens"], 1_200);
        assert_eq!(wire["pinnedCounts"]["14"], 2);
        assert_eq!(wire["roomNotifications"]["14"]["mode"], "muted");
        assert_eq!(serde_json::from_value::<SyncResponse>(wire).unwrap(), resp);
    }

    #[test]
    fn sync_agent_summary_back_compat_and_round_trip() {
        let legacy: SyncAgentSummary = serde_json::from_value(serde_json::json!({
            "agentId": "helper-1",
            "name": "Helper",
            "enabled": true,
            "availabilityStatus": "active",
            "principalKind": "internal_specialist",
            "homeSpaceId": 1
        }))
        .unwrap();
        assert_eq!(legacy.avatar, None);
        assert_eq!(legacy.accent, None);
        assert_eq!(legacy.last_active_at, None);

        let legacy_json = serde_json::to_value(&legacy).unwrap();
        for key in ["avatar", "accent", "lastActiveAt"] {
            assert!(
                legacy_json.get(key).is_none(),
                "expected None field {key} to be omitted"
            );
        }

        let mut populated = legacy;
        populated.avatar = Some("owl".to_owned());
        populated.accent = Some("indigo".to_owned());
        populated.last_active_at = Some(Timestamp::new("2026-12-31T11:45:00.000Z"));
        let encoded = serde_json::to_value(&populated).unwrap();
        assert_eq!(encoded["avatar"], "owl");
        assert_eq!(encoded["accent"], "indigo");
        assert_eq!(encoded["lastActiveAt"], "2026-12-31T11:45:00.000Z");
        assert_eq!(
            serde_json::from_value::<SyncAgentSummary>(encoded).unwrap(),
            populated
        );
    }

    #[test]
    fn sync_message_flattens_chat_message_and_preserves_client_id_and_guest() {
        let raw = serde_json::json!({
            "id": 9,
            "mine": false,
            "text": "hello",
            "time": "now",
            "at": "2026-12-24T12:00:00.000Z",
            "files": [],
            "clientId": "0194b-abc",
            "isGuestAuthored": true
        });
        let msg: SyncMessage = serde_json::from_value(raw).unwrap();
        assert_eq!(msg.message.id.get(), 9);
        assert_eq!(msg.client_id.as_deref(), Some("0194b-abc"));
        assert!(msg.is_guest_authored);
        let back = serde_json::to_value(&msg).unwrap();
        assert_eq!(back["clientId"], "0194b-abc");
        assert_eq!(back["isGuestAuthored"], true);
    }

    #[test]
    fn sse_v5_event_payloads_round_trip() {
        let ev = GroupInfoUpdatedEvent {
            seq: 77,
            room_id: RoomId::new(14),
            group_info: None,
            members: None,
            member: None,
            removed_agent_id: Some("guest-1".to_owned()),
        };
        let wire = serde_json::to_value(&ev).unwrap();
        assert_eq!(wire["seq"], 77);
        assert_eq!(wire["roomId"], 14);
        assert_eq!(wire["removedAgentId"], "guest-1");
        assert_eq!(
            serde_json::from_value::<GroupInfoUpdatedEvent>(wire).unwrap(),
            ev
        );
    }
}
