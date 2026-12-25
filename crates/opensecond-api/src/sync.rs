//! Cursor-based delta sync (`GET /api/sync`) and typed SSE `v=5` entity event contracts.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::agents::AgentRow;
use crate::approvals::Approval;
use crate::canonical_threads::ThreadSummary;
use crate::chat::ChatMessage;
use crate::ids::{ApprovalId, RoomId};
use crate::rooms::RoomRow;
use crate::scopes::{GroupInfoResponse, GroupMemberView};
use crate::serde_util::is_false;
use crate::spaces::SpaceView;
use crate::time::Timestamp;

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
        assert_eq!(wire["tombstones"][0]["entityKind"], "room_member");
        assert_eq!(wire["tombstones"][0]["entityId"], "14:researcher");
        assert_eq!(wire["tombstones"][0]["roomId"], 14);
        assert_eq!(wire["tombstones"][0]["seq"], 41);
        assert_eq!(serde_json::from_value::<SyncResponse>(wire).unwrap(), resp);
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
