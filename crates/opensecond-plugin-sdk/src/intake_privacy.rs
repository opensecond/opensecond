//! Persisted intake privacy policy shared between the server settings API and messaging intake
//! routing.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Setting key name storing [`IntakePrivacyConfig`] in the settings store.
pub const INTAKE_PRIVACY_SETTING_KEY: &str = "intakePrivacy";

/// Persisted intake privacy and routing overrides.
///
/// All collections default to empty so existing installations keep working with zero migrations.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntakePrivacyConfig {
    /// Exact chat IDs that must never leave local storage for cloud rooms or `RoomId::MAIN`.
    #[serde(default)]
    pub local_only_chats: BTreeSet<String>,
    /// Transport, raw source, or account keys (e.g. `"whatsapp"`, `"imessage"`, `"gmail:home"`)
    /// that must never leave local storage for cloud rooms or `RoomId::MAIN`.
    #[serde(default)]
    pub local_only_sources: BTreeSet<String>,
    /// Room IDs explicitly cleared as local-only sinks (`allows_cloud = false`).
    /// Rooms not listed here are treated as cloud-backed (`allows_cloud = true`).
    #[serde(default)]
    pub local_only_rooms: BTreeSet<i64>,
    /// Explicit chat ID to destination room ID overrides (highest Stage 1 priority).
    #[serde(default)]
    pub chat_room_overrides: BTreeMap<String, i64>,
    /// Explicit transport/account key to destination room ID overrides.
    #[serde(default)]
    pub source_room_overrides: BTreeMap<String, i64>,
}
