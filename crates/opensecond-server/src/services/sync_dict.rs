//! Static Zstd dictionary (`v1`) negotiation and compression helpers for `GET /api/sync`.
//!
//! The embedded dictionary (`sync_dict_v1.zdict`, 24 KiB, dict ID `1`) is trained strictly on
//! synthetic OpenSecond `/api/sync` JSON schema vocabulary (keys, enum values, and ISO-8601
//! timestamp prefixes) with zero private or user data.

use std::io::Read as _;
use std::sync::OnceLock;

use zstd::dict::{DecoderDictionary, EncoderDictionary};

/// Header name used to opt into the static Zstd dictionary (`x-opensecond-zstd-dict`).
pub const SYNC_ZSTD_DICT_HEADER: &str = opensecond_api::headers::OPENSECOND_ZSTD_DICT;

/// Supported static Zstd dictionary version tag (`v1`).
pub const SYNC_ZSTD_DICT_VERSION: &str = opensecond_api::headers::OPENSECOND_ZSTD_DICT_V1;

/// Embedded deterministic static Zstd dictionary bytes (`v1`).
pub const SYNC_ZSTD_DICT_V1_BYTES: &[u8] = include_bytes!("sync_dict_v1.zdict");

const SYNC_ZSTD_DICT_LEVEL: i32 = 3;

static ENCODER_DICT_V1: OnceLock<Option<EncoderDictionary<'static>>> = OnceLock::new();
static DECODER_DICT_V1: OnceLock<Option<DecoderDictionary<'static>>> = OnceLock::new();

fn encoder_dict_v1() -> Option<&'static EncoderDictionary<'static>> {
    ENCODER_DICT_V1
        .get_or_init(|| {
            EncoderDictionary::try_copy(SYNC_ZSTD_DICT_V1_BYTES, SYNC_ZSTD_DICT_LEVEL).ok()
        })
        .as_ref()
}

fn decoder_dict_v1() -> Option<&'static DecoderDictionary<'static>> {
    DECODER_DICT_V1
        .get_or_init(|| DecoderDictionary::try_copy(SYNC_ZSTD_DICT_V1_BYTES).ok())
        .as_ref()
}

/// Returns `true` when `header_value` requests exact static dictionary version `v1`.
#[must_use]
pub fn requests_dict_v1(header_value: Option<&str>) -> bool {
    header_value.is_some_and(|raw| {
        raw.split(',')
            .any(|token| token.trim() == SYNC_ZSTD_DICT_VERSION)
    })
}

/// Compresses `input` using the embedded `v1` static Zstd dictionary at compression level 3.
#[must_use]
pub fn compress_with_dict_v1(input: &[u8]) -> Option<Vec<u8>> {
    let dict = encoder_dict_v1()?;
    let mut compressor = zstd::bulk::Compressor::with_prepared_dictionary(dict).ok()?;
    compressor.compress(input).ok()
}

/// Decompresses a frame encoded with the embedded `v1` static Zstd dictionary.
///
/// # Errors
///
/// Returns an [`std::io::Error`] if the dictionary cannot initialize or the payload is not a
/// valid `v1` dictionary-compressed Zstd frame.
pub fn decompress_with_dict_v1(compressed: &[u8]) -> std::io::Result<Vec<u8>> {
    let dict = decoder_dict_v1().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "static zstd dictionary v1 failed to initialize",
        )
    })?;
    let mut decoder = zstd::stream::Decoder::with_prepared_dictionary(compressed, dict)?;
    let mut out = Vec::new();
    decoder.read_to_end(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use opensecond_api::agents::{AgentAvailabilityStatus, AgentPrincipalKind, AgentRow};
    use opensecond_api::chat::ChatMessage;
    use opensecond_api::ids::{ConfiguredAgentId, MessageId, RoomId};
    use opensecond_api::room_context::RoomContextUsage;
    use opensecond_api::room_notifications::{
        NotificationMode, NotificationPreview, NotificationPriority, NotificationSound,
        RoomNotificationPrefs,
    };
    use opensecond_api::rooms::RoomRow;
    use opensecond_api::scopes::{AgentMode, GroupMemberView};
    use opensecond_api::spaces::SpaceView;
    use opensecond_api::sync::{
        SyncAgentSummary, SyncEntityEntry, SyncEntityKind, SyncGroupMemberSummary,
        SyncGroupSummary, SyncMessage, SyncResponse, SyncRoomMember, SyncTombstone,
    };
    use opensecond_api::tasks::ProjectStatus;
    use opensecond_api::time::Timestamp;

    use super::*;

    fn sample_room(id: i64, name: &str) -> RoomRow {
        RoomRow {
            id: RoomId::new(id),
            name: name.to_owned(),
            project: None,
            goal: None,
            active: true,
            status: ProjectStatus::Active,
            paused_until: None,
            unread: 1,
            needs: 0,
            ask: None,
            ask_id: None,
            busy: false,
            doing: None,
            working: Vec::new(),
            last: Some("Draft summary is ready for review.".to_owned()),
            last_at: Some(Timestamp::new("2026-12-26T09:15:30.000Z")),
            last_mine: false,
            last_id: Some(MessageId::new(id * 10)),
            parent: (id > 1).then_some(RoomId::new(1)),
            task: None,
            anchor: None,
            notifications: Some(RoomNotificationPrefs {
                mode: NotificationMode::Important,
                priority: NotificationPriority::Normal,
                sound: NotificationSound::Default,
                preview: NotificationPreview::Full,
                ..RoomNotificationPrefs::default()
            }),
            space: Some(1),
            visibility: Some("private".to_owned()),
            kind: Some("ongoing".to_owned()),
            starred: Some(false),
            agents: None,
            external_connections: None,
            group_brief: Some("Coordinate milestone updates and review open items.".to_owned()),
            group_brief_version: 2,
            group_brief_updated_by: Some("owner".to_owned()),
            lead_agent_id: Some(ConfiguredAgentId::new("coordinator")),
            can_report: true,
            assigned_agent_id: None,
            provider_driver: None,
            project_name: None,
            device_name: None,
            device_online: None,
            device_last_seen: None,
            device_is_cloud: false,
            branch: None,
            worktree: false,
            diff_added: None,
            diff_removed: None,
            diff_files: None,
            pr_number: None,
            pr_state: None,
            settled: false,
        }
    }

    fn sample_message(id: i64, text: &str, client_id: Option<&str>) -> SyncMessage {
        SyncMessage {
            message: ChatMessage {
                id: MessageId::new(id),
                mine: id % 2 == 0,
                event: false,
                text: text.to_owned(),
                time: "now".to_owned(),
                at: Timestamp::new("2026-12-26T09:15:30.000Z"),
                files: Vec::new(),
                reply: None,
                quotes: Vec::new(),
                refs: Vec::new(),
                trace: None,
                threads: Vec::new(),
                rollup: None,
                pinned: false,
                proposals: Vec::new(),
                suggested_replies: Vec::new(),
                author_agent_id: Some(ConfiguredAgentId::new("coordinator")),
                blocks: Vec::new(),
                recalled_from: Vec::new(),
                queued: false,
            },
            client_id: client_id.map(str::to_owned),
            is_guest_authored: false,
        }
    }

    fn sample_agent(id: &str, name: &str, room: i64) -> AgentRow {
        AgentRow {
            id: ConfiguredAgentId::new(id),
            name: name.to_owned(),
            principal: "owner".to_owned(),
            room: Some(RoomId::new(room)),
            dm_room_id: Some(RoomId::new(room)),
            max_concurrent_threads: 4,
            home_space: 1,
            principal_kind: AgentPrincipalKind::InternalSpecialist,
            enabled: true,
            pending_approvals: 0,
            surface: None,
            drawer_lead: None,
            reports_to: None,
            role_tier: None,
            depth: None,
            visibility_mode: Some(opensecond_api::agents::AgentVisibilityMode::Auto),
            escalation_policy: Some(opensecond_api::agents::AgentEscalationPolicy::OneHop),
            escalation_note: None,
            budget_limit_cents: None,
            budget_spent_cents: 0,
            budget: None,
            work_summary: None,
            avatar: None,
            accent: None,
            last_active_at: None,
        }
    }

    fn sample_member(room_id: i64, agent_id: &str, name: &str) -> SyncRoomMember {
        SyncRoomMember {
            room_id: RoomId::new(room_id),
            member: GroupMemberView {
                agent_id: ConfiguredAgentId::new(agent_id),
                name: name.to_owned(),
                role: Some("Coordinator".to_owned()),
                avatar: None,
                mode: AgentMode::Listen,
                is_lead: true,
                scope_role: "member".to_owned(),
                is_guest: false,
                share_past_messages: true,
                history_cutoff_message_id: None,
                home_space_id: 1,
                home_space_name: "Personal".to_owned(),
                principal_kind: AgentPrincipalKind::InternalSpecialist,
                availability_status: AgentAvailabilityStatus::Active,
                joined_at: Timestamp::new("2026-12-26T08:00:00.000Z"),
            },
        }
    }

    #[test]
    fn dict_v1_header_negotiation() {
        assert!(requests_dict_v1(Some("v1")));
        assert!(requests_dict_v1(Some(" v1 ")));
        assert!(requests_dict_v1(Some("v1, v2")));
        assert!(requests_dict_v1(Some("v2, v1")));
        assert!(!requests_dict_v1(None));
        assert!(!requests_dict_v1(Some("")));
        assert!(!requests_dict_v1(Some("v2")));
        assert!(!requests_dict_v1(Some("v10")));
        assert!(!requests_dict_v1(Some("gzip")));
    }

    #[test]
    fn dict_v1_metadata_and_magic() {
        assert!(
            (16_384..=32_768).contains(&SYNC_ZSTD_DICT_V1_BYTES.len()),
            "unexpected dict size: {}",
            SYNC_ZSTD_DICT_V1_BYTES.len()
        );
        assert_eq!(
            &SYNC_ZSTD_DICT_V1_BYTES[..4],
            &[0x37, 0xA4, 0x30, 0xEC],
            "expected zstd dictionary magic header"
        );
        assert_eq!(SYNC_ZSTD_DICT_HEADER, "x-opensecond-zstd-dict");
        assert_eq!(SYNC_ZSTD_DICT_VERSION, "v1");
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "verifies 3 representative 1-8 KiB envelopes for dict compression gain and round-trip"
    )]
    fn dict_v1_achieves_at_least_20_percent_reduction_over_plain_zstd_and_round_trips() {
        // 1. Small delta (~1.5 KiB)
        let mut delta_msgs = BTreeMap::new();
        delta_msgs.insert(
            "3".to_owned(),
            vec![
                sample_message(101, "Updated the milestone checklist.", Some("c-101")),
                sample_message(102, "No blockers found in the review.", Some("c-102")),
            ],
        );
        let small_delta = SyncResponse {
            seq: 2048,
            reset: false,
            has_more: false,
            server_time: Timestamp::new("2026-12-26T09:16:00.000Z"),
            server_schema_epoch: "v1".to_owned(),
            spaces: Vec::new(),
            rooms: vec![sample_room(3, "Planning 3")],
            agents: Vec::new(),
            room_members: vec![sample_member(3, "coordinator", "Coordinator")],
            messages_by_room: delta_msgs,
            threads: Vec::new(),
            approvals: Vec::new(),
            entities: vec![SyncEntityEntry {
                kind: "room_notifications".to_owned(),
                entity_key: "3".to_owned(),
                room_id: Some(RoomId::new(3)),
                payload: serde_json::json!({
                    "mode": "important",
                    "priority": "normal",
                    "sound": "default",
                    "preview": "full"
                }),
                etag: None,
                sync_seq: Some(2048),
                expires_at: None,
            }],
            tombstones: vec![SyncTombstone {
                entity_kind: SyncEntityKind::RoomMember,
                entity_id: "3:helper-2".to_owned(),
                room_id: Some(RoomId::new(3)),
                seq: Some(2047),
            }],
            agent_summaries: Vec::new(),
            group_summaries: Vec::new(),
            room_contexts: BTreeMap::new(),
            pinned_counts: BTreeMap::new(),
            room_notifications: BTreeMap::new(),
        };

        // 2. Medium bootstrap with folded summaries (~3.5 KiB)
        let mut med_msgs = BTreeMap::new();
        med_msgs.insert(
            "1".to_owned(),
            vec![sample_message(
                11,
                "Summary updated for the cycle.",
                Some("m-11"),
            )],
        );
        med_msgs.insert(
            "2".to_owned(),
            vec![sample_message(
                21,
                "Checked schedule and flagged items.",
                Some("m-21"),
            )],
        );
        let mut med_contexts = BTreeMap::new();
        med_contexts.insert(
            "1".to_owned(),
            RoomContextUsage {
                used_tokens: 18_400,
                max_tokens: 200_000,
                percent: 9,
                input_tokens: None,
                cache_read_tokens: None,
                cache_write_tokens: None,
                model: Some("default-model".to_owned()),
                estimated: false,
                compacted_at: None,
                updated_at: Timestamp::new("2026-12-26T09:14:00.000Z"),
            },
        );
        let mut med_pins = BTreeMap::new();
        med_pins.insert("1".to_owned(), 2);
        let mut med_notifs = BTreeMap::new();
        med_notifs.insert(
            "1".to_owned(),
            RoomNotificationPrefs {
                mode: NotificationMode::Important,
                priority: NotificationPriority::Normal,
                sound: NotificationSound::Default,
                preview: NotificationPreview::Full,
                ..RoomNotificationPrefs::default()
            },
        );
        let medium_bootstrap = SyncResponse {
            seq: 2050,
            reset: false,
            has_more: false,
            server_time: Timestamp::new("2026-12-26T09:16:05.000Z"),
            server_schema_epoch: "v1".to_owned(),
            spaces: vec![SpaceView {
                id: 1,
                name: "Personal".to_owned(),
                kind: "personal".to_owned(),
                personal: true,
                slug: Some("space-1".to_owned()),
                description: None,
                accent: None,
                default_model: None,
                home: Some(1),
                created_at: Timestamp::new("2026-12-20T08:00:00.000Z"),
            }],
            rooms: vec![sample_room(1, "General 1"), sample_room(2, "Operations 2")],
            agents: vec![sample_agent("coordinator", "Coordinator", 1)],
            room_members: vec![
                sample_member(1, "coordinator", "Coordinator"),
                sample_member(2, "analyst", "Analyst"),
            ],
            messages_by_room: med_msgs,
            threads: Vec::new(),
            approvals: Vec::new(),
            entities: Vec::new(),
            tombstones: Vec::new(),
            agent_summaries: vec![SyncAgentSummary {
                agent_id: ConfiguredAgentId::new("coordinator"),
                name: "Coordinator".to_owned(),
                role: Some("Coordinator".to_owned()),
                enabled: true,
                availability_status: AgentAvailabilityStatus::Active,
                principal_kind: AgentPrincipalKind::InternalSpecialist,
                home_space_id: 1,
                model_label: Some("Auto (default-model)".to_owned()),
                capabilities: vec!["tool:search".to_owned(), "mcp:calendar".to_owned()],
                pending_approvals: 0,
                notification_mode: Some(NotificationMode::All),
                avatar: None,
                accent: None,
                last_active_at: None,
            }],
            group_summaries: vec![SyncGroupSummary {
                room_id: RoomId::new(1),
                member_count: 2,
                agent_count: 1,
                guest_count: 0,
                lead_agent_id: Some(ConfiguredAgentId::new("coordinator")),
                brief_preview: Some(
                    "Coordinate milestone updates and review open items.".to_owned(),
                ),
                brief_version: 2,
                members: vec![SyncGroupMemberSummary {
                    agent_id: ConfiguredAgentId::new("coordinator"),
                    name: "Coordinator".to_owned(),
                    role: Some("Coordinator".to_owned()),
                    mode: AgentMode::Listen,
                    is_lead: true,
                    is_guest: false,
                    availability_status: AgentAvailabilityStatus::Active,
                }],
            }],
            room_contexts: med_contexts,
            pinned_counts: med_pins,
            room_notifications: med_notifs,
        };

        // 3. Larger multi-room bootstrap with summaries (~7 KiB)
        let mut large_msgs = BTreeMap::new();
        let mut large_rooms = Vec::new();
        let mut large_members = Vec::new();
        let mut large_groups = Vec::new();
        let mut large_contexts = BTreeMap::new();
        let mut large_pins = BTreeMap::new();
        let mut large_notifs = BTreeMap::new();
        for rid in 1..=3 {
            large_rooms.push(sample_room(rid, &format!("Engineering {rid}")));
            large_members.push(sample_member(rid, "coordinator", "Coordinator"));
            large_msgs.insert(
                rid.to_string(),
                vec![
                    sample_message(rid * 100 + 1, "Added notes to the shared summary.", None),
                    sample_message(
                        rid * 100 + 2,
                        "Ready for confirmation before sharing.",
                        None,
                    ),
                ],
            );
            large_groups.push(SyncGroupSummary {
                room_id: RoomId::new(rid),
                member_count: 2,
                agent_count: 1,
                guest_count: 0,
                lead_agent_id: Some(ConfiguredAgentId::new("coordinator")),
                brief_preview: Some("Weekly planning notes and follow-up actions.".to_owned()),
                brief_version: 1,
                members: vec![SyncGroupMemberSummary {
                    agent_id: ConfiguredAgentId::new("coordinator"),
                    name: "Coordinator".to_owned(),
                    role: Some("Engineer".to_owned()),
                    mode: AgentMode::Active,
                    is_lead: true,
                    is_guest: false,
                    availability_status: AgentAvailabilityStatus::Active,
                }],
            });
            large_contexts.insert(
                rid.to_string(),
                RoomContextUsage {
                    used_tokens: 42_000,
                    max_tokens: 200_000,
                    percent: 21,
                    input_tokens: None,
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    model: Some("default-model".to_owned()),
                    estimated: false,
                    compacted_at: None,
                    updated_at: Timestamp::new("2026-12-26T09:14:00.000Z"),
                },
            );
            large_pins.insert(rid.to_string(), 1);
            large_notifs.insert(
                rid.to_string(),
                RoomNotificationPrefs {
                    mode: NotificationMode::Important,
                    priority: NotificationPriority::Normal,
                    sound: NotificationSound::Chime,
                    preview: NotificationPreview::RoomOnly,
                    ..RoomNotificationPrefs::default()
                },
            );
        }
        let large_bootstrap = SyncResponse {
            seq: 2060,
            reset: true,
            has_more: false,
            server_time: Timestamp::new("2026-12-26T09:16:10.000Z"),
            server_schema_epoch: "v1".to_owned(),
            spaces: vec![SpaceView {
                id: 1,
                name: "Workspace".to_owned(),
                kind: "shared".to_owned(),
                personal: false,
                slug: Some("space-1".to_owned()),
                description: None,
                accent: None,
                default_model: None,
                home: None,
                created_at: Timestamp::new("2026-12-20T08:00:00.000Z"),
            }],
            rooms: large_rooms,
            agents: vec![
                sample_agent("coordinator", "Coordinator", 1),
                sample_agent("analyst", "Analyst", 2),
            ],
            room_members: large_members,
            messages_by_room: large_msgs,
            threads: Vec::new(),
            approvals: Vec::new(),
            entities: Vec::new(),
            tombstones: Vec::new(),
            agent_summaries: vec![
                SyncAgentSummary {
                    agent_id: ConfiguredAgentId::new("coordinator"),
                    name: "Coordinator".to_owned(),
                    role: Some("Coordinator".to_owned()),
                    enabled: true,
                    availability_status: AgentAvailabilityStatus::Active,
                    principal_kind: AgentPrincipalKind::InternalSpecialist,
                    home_space_id: 1,
                    model_label: Some("Auto (default-model)".to_owned()),
                    capabilities: vec!["tool:read".to_owned(), "tool:write".to_owned()],
                    pending_approvals: 0,
                    notification_mode: Some(NotificationMode::All),
                    avatar: None,
                    accent: None,
                    last_active_at: None,
                },
                SyncAgentSummary {
                    agent_id: ConfiguredAgentId::new("analyst"),
                    name: "Analyst".to_owned(),
                    role: Some("Analyst".to_owned()),
                    enabled: true,
                    availability_status: AgentAvailabilityStatus::Idle,
                    principal_kind: AgentPrincipalKind::InternalSpecialist,
                    home_space_id: 1,
                    model_label: Some("Auto".to_owned()),
                    capabilities: vec!["tool:search".to_owned()],
                    pending_approvals: 1,
                    notification_mode: Some(NotificationMode::Important),
                    avatar: None,
                    accent: None,
                    last_active_at: None,
                },
            ],
            group_summaries: large_groups,
            room_contexts: large_contexts,
            pinned_counts: large_pins,
            room_notifications: large_notifs,
        };

        for (label, envelope) in [
            ("small_delta", small_delta),
            ("medium_bootstrap", medium_bootstrap),
            ("large_bootstrap", large_bootstrap),
        ] {
            let json = serde_json::to_vec(&envelope).expect("serialize envelope");
            assert!(
                (1_024..=8_192).contains(&json.len()),
                "{label} json len {} outside 1..=8 KiB",
                json.len()
            );
            let plain = zstd::bulk::compress(&json, 3).expect("plain zstd compress");
            let dict = compress_with_dict_v1(&json).expect("dict zstd compress");
            assert!(
                zstd::stream::decode_all(&dict[..]).is_err(),
                "{label}: dict frame must not decode without the dictionary"
            );
            let round_trip = decompress_with_dict_v1(&dict).expect("dict round-trip decode");
            assert_eq!(round_trip, json, "{label}: round-trip mismatch");
            assert!(
                dict.len() * 100 <= plain.len() * 80,
                "{label}: expected >= 20% reduction over plain zstd (raw={} plain={} dict={})",
                json.len(),
                plain.len(),
                dict.len()
            );
        }
    }
}
