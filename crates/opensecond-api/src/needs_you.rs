//! Needs You urgency tiers and 1-hour channel digest rollup card DTOs.

use serde::{Deserialize, Serialize};

use crate::ids::{ApprovalId, RoomId, TaskId};
use crate::open_enum::open_enum;
use crate::time::Timestamp;

open_enum! {
    /// Calm 3-tier urgency policy governing push, sound, haptic, Live Activity, and digest ordering.
    #[derive(Default)]
    pub enum UrgencyTier {
        /// Badge/dot only: zero push, zero sound, zero haptics.
        Quiet = "quiet",
        /// One quiet push + Lock Screen / Live Activity summary; no sound escalation or repeat nudge.
        #[default]
        Soon = "soon",
        /// Arrival sound + haptic + at most one nudge at 30 minutes.
        Now = "now",
    }
}

/// One waiting item row inside a [`NeedsYouDigestBlock`] posted on the hour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NeedsYouDigestItem {
    /// Stable deduplication key (e.g. `"approval:7"` or `"task:42"`).
    pub key: String,
    /// Urgency tier controlling visual emphasis and sort order (`Now` pinned first).
    pub urgency: UrgencyTier,
    /// Agent attribution label.
    pub agent_name: String,
    /// Concise single-line item summary.
    pub title: String,
    /// Timestamp when the item started waiting.
    pub waiting_since: Timestamp,
    /// Pre-formatted wait age (`"<1m"`, `"12m"`, `"2h"`, `"3d"`).
    pub waiting_label: String,
    /// Linked task id, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    /// Linked approval id, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<ApprovalId>,
    /// Linked room id to open on tap, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<RoomId>,
    /// Primary row action label (`"Review"` or `"Open"`).
    pub action_label: String,
}

/// Structured 1-hour Needs You rollup card attached to a channel digest message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NeedsYouDigestBlock {
    /// Concise digest header (e.g. `"3 items waiting for you · 1h digest"`).
    pub title: String,
    /// When the digest was generated.
    pub generated_at: Timestamp,
    /// Waiting items sorted with `Now` pinned first, then `Soon`, then `Quiet`.
    #[serde(default)]
    pub items: Vec<NeedsYouDigestItem>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urgency_tier_defaults_to_soon_and_tolerates_unknown_words() {
        assert_eq!(UrgencyTier::default(), UrgencyTier::Soon);
        let parsed: UrgencyTier = serde_json::from_str(r#""critical""#).unwrap();
        assert_eq!(parsed, UrgencyTier::Other("critical".to_owned()));
        assert_eq!(
            serde_json::to_string(&UrgencyTier::Now).unwrap(),
            r#""now""#
        );
    }

    #[test]
    fn digest_block_round_trips_in_camel_case() {
        let block = NeedsYouDigestBlock {
            title: "1 item waiting for you · 1h digest".to_owned(),
            generated_at: Timestamp::from("2026-12-23T13:00:00Z".to_owned()),
            items: vec![NeedsYouDigestItem {
                key: "approval:7".to_owned(),
                urgency: UrgencyTier::Now,
                agent_name: "Lead".to_owned(),
                title: "Deploy billing fix".to_owned(),
                waiting_since: Timestamp::from("2026-12-23T12:22:00Z".to_owned()),
                waiting_label: "38m".to_owned(),
                task_id: None,
                approval_id: Some(ApprovalId::new(7)),
                room_id: Some(RoomId::MAIN),
                action_label: "Review".to_owned(),
            }],
        };
        let json = serde_json::to_string(&block).unwrap();
        assert!(json.contains(r#""generatedAt""#), "{json}");
        assert!(json.contains(r#""agentName":"Lead""#), "{json}");
        assert!(json.contains(r#""waitingLabel":"38m""#), "{json}");
        assert!(json.contains(r#""approvalId":7"#), "{json}");
        assert_eq!(
            serde_json::from_str::<NeedsYouDigestBlock>(&json).unwrap(),
            block
        );
    }
}
