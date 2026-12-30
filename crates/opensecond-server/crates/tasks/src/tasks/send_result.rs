//! Persisted send-card tap outcomes shared between task shaping and the guard rails' send tap.

use std::collections::BTreeMap;

use opensecond_db::SettingKey;
use serde::{Deserialize, Serialize};

/// What the owner's tap came to, as the app shows it on the task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    /// `sending`, `sent`, `failed` or `canceled`.
    pub state: String,
    /// When.
    pub at: String,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// `Slack` or `WhatsApp`.
    #[serde(default)]
    pub via: String,
    /// Who it was for.
    #[serde(default)]
    pub to: String,
}

/// Setting key storing the most recent send-card tap outcome per task id.
pub const RESULTS: SettingKey<BTreeMap<String, SendResult>> = SettingKey::new("sendTaps");
