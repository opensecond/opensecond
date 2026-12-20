//! Intake privacy: which inbound chats and sources stay on this machine, which rooms are
//! local-only sinks, and explicit chat/source room overrides. `GET /api/privacy/intake` reads
//! it; `PUT /api/privacy/intake` replaces the fields it is given.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The most entries one list or override map may hold.
pub const MAX_ENTRIES: usize = 1_000;
/// The longest chat or source key, in characters.
pub const MAX_KEY_CHARS: usize = 256;

/// `GET /api/privacy/intake` (and `PUT`'s answer).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct IntakePrivacyView {
    /// Chat ids (`wa:…`, `slack:<ws>:#chan`, `email:<acct>:<addr>`) that never reach a cloud
    /// room or Main, lowercased.
    pub local_only_chats: Vec<String>,
    /// Transports, raw sources or accounts (`whatsapp`, `imessage`, `gmail:home`) that never
    /// reach a cloud room or Main, lowercased.
    pub local_only_sources: Vec<String>,
    /// Rooms cleared as local-only destinations.
    pub local_only_rooms: Vec<i64>,
    /// Chat id to destination room id: the highest-priority routing rule.
    pub chat_room_overrides: BTreeMap<String, i64>,
    /// Transport or account key to destination room id.
    pub source_room_overrides: BTreeMap<String, i64>,
}

/// `PUT /api/privacy/intake`: each field given replaces that list or map; a field left out
/// keeps what is saved.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IntakePrivacyUpdate {
    /// Chat ids kept local-only, up to 1,000 of 1 to 256 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_only_chats: Option<Vec<String>>,
    /// Sources or accounts kept local-only, up to 1,000 of 1 to 256 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_only_sources: Option<Vec<String>>,
    /// Rooms cleared as local-only destinations (existing rooms, never Main).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_only_rooms: Option<Vec<i64>>,
    /// Chat id to destination room id (an existing, unarchived room).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_room_overrides: Option<BTreeMap<String, i64>>,
    /// Transport or account key to destination room id (an existing, unarchived room).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_room_overrides: Option<BTreeMap<String, i64>>,
}
