//! Pure Needs You urgency-tier classification, cooldown/nudge policy, Lock Screen phrasing, and
//! 1-hour channel digest rollup rules (zero I/O, explicit timestamps).

use std::fmt;

use jiff::{SignedDuration, Timestamp};

use crate::approvals::ActionKind;
use crate::ids::{ApprovalId, RoomId};
use crate::room_notifications::{NotificationPriority, NotificationSound};
use crate::task::TaskId;

/// Delay before a `Now`-tier item sends its single follow-up nudge.
pub const NOW_NUDGE_AFTER: SignedDuration = SignedDuration::from_mins(30);

/// Maximum number of follow-up nudges ever sent for a `Now`-tier item.
pub const MAX_NOW_NUDGES: u8 = 1;

/// Minimum interval between consecutive 1-hour channel digest rollups.
pub const DIGEST_INTERVAL: SignedDuration = SignedDuration::from_hours(1);

/// Remaining expiry window inside which a pending approval escalates to [`UrgencyTier::Now`].
pub const EXPIRING_SOON_WINDOW: SignedDuration = SignedDuration::from_hours(4);

/// Calm 3-tier urgency policy for Needs You items (`Quiet < Soon < Now`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UrgencyTier {
    /// Sidebar/island badge or dot only: zero push, zero sound, zero haptics.
    Quiet,
    /// Single quiet push + Lock Screen / Live Activity summary; no sound escalation or repeat nag.
    #[default]
    Soon,
    /// Arrival sound + subtle haptic + at most one nudge at 30 minutes.
    Now,
}

impl UrgencyTier {
    /// Canonical lowercase wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Quiet => "quiet",
            Self::Soon => "soon",
            Self::Now => "now",
        }
    }

    /// Human-readable label shown inside digests and summaries.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Quiet => "Quiet",
            Self::Soon => "Soon",
            Self::Now => "Now",
        }
    }

    /// Parses a wire urgency tier string.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "quiet" => Some(Self::Quiet),
            "soon" => Some(Self::Soon),
            "now" => Some(Self::Now),
            _ => None,
        }
    }
}

impl fmt::Display for UrgencyTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Classifies the urgency tier of a pending approval request.
#[must_use]
pub fn classify_approval_urgency(
    kind: ActionKind,
    expires_at: Option<Timestamp>,
    amount_cents: Option<u64>,
    now: Timestamp,
) -> UrgencyTier {
    let expiring_soon =
        expires_at.is_some_and(|exp| exp.duration_since(now) <= EXPIRING_SOON_WINDOW);
    if kind.is_fixed_core()
        || matches!(kind, ActionKind::Deploy | ActionKind::Merge)
        || amount_cents.is_some()
        || expiring_soon
    {
        UrgencyTier::Now
    } else if matches!(
        kind,
        ActionKind::Send | ActionKind::Post | ActionKind::Create
    ) {
        UrgencyTier::Soon
    } else {
        UrgencyTier::Quiet
    }
}

/// Inputs used to classify the urgency tier of a waiting task ask or decision card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AskUrgencyInput<'a> {
    /// Ask kind word (`"approve"`, `"choose"`, `"do"`).
    pub kind: Option<&'a str>,
    /// Task priority (`0` none, `1` urgent, `2` high, `3` medium, `4` low).
    pub priority: i32,
    /// Whether the deadline is an external hard constraint.
    pub hard_deadline: bool,
    /// Calendar days until `decide_by` (negative when overdue).
    pub decide_by_days: Option<i64>,
    /// Whether active assistant work is blocked on this answer.
    pub blocks_active_work: bool,
    /// Whether the task's project is paused.
    pub paused: bool,
}

/// Classifies the urgency tier of a waiting task ask or decision card.
#[must_use]
pub fn classify_ask_urgency(input: AskUrgencyInput<'_>) -> UrgencyTier {
    if input.paused || input.decide_by_days.is_some_and(|d| d > 7) {
        return UrgencyTier::Quiet;
    }
    let due_within_day = input.decide_by_days.is_some_and(|d| d <= 1);
    let is_approve = input.kind == Some("approve");
    let is_choose = input.kind == Some("choose");
    if input.priority == 1
        || (input.hard_deadline && due_within_day)
        || (is_approve && (input.priority == 2 || input.hard_deadline || due_within_day))
    {
        UrgencyTier::Now
    } else if input.priority == 2
        || due_within_day
        || is_approve
        || (is_choose && input.blocks_active_work)
    {
        UrgencyTier::Soon
    } else {
        UrgencyTier::Quiet
    }
}

/// Formats the calm 1-tap Lock Screen / Live Activity summary line.
#[must_use]
pub fn format_lock_screen_summary(agent_name: &str, kind: Option<&str>) -> String {
    let cleaned = agent_name.split_whitespace().collect::<Vec<_>>().join(" ");
    let who = if cleaned.is_empty() {
        "Assistant"
    } else {
        cleaned.as_str()
    };
    match kind {
        Some("choose") => format!("{who} needs a choice · 1 tap"),
        Some("approve") => format!("{who} needs an approval · 1 tap"),
        _ => format!("{who} needs your input · 1 tap"),
    }
}

/// Initial notification routing decision derived from a Needs You item's [`UrgencyTier`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationPlan {
    /// Quiet badge/dot only: zero push, zero sound, zero haptic.
    BadgeOnly,
    /// Single quiet push with Lock Screen / Live Activity summary.
    QuietPush {
        /// Delivery priority (`Passive`).
        priority: NotificationPriority,
        /// Alert sound (`Silent`).
        sound: NotificationSound,
        /// 1-tap Lock Screen summary.
        summary: String,
        /// Whether a Live Activity may start for this item.
        live_activity: bool,
    },
    /// Urgent push with sound, subtle haptic, and at most one 30-minute nudge.
    UrgentPush {
        /// Delivery priority (`TimeSensitive`).
        priority: NotificationPriority,
        /// Alert sound (`Default`).
        sound: NotificationSound,
        /// Whether to trigger haptic feedback.
        haptic: bool,
        /// 1-tap Lock Screen summary.
        summary: String,
        /// Whether a Live Activity may start for this item.
        live_activity: bool,
    },
}

/// Computes the initial notification plan for a newly created Needs You item.
#[must_use]
pub fn initial_notification_plan(
    tier: UrgencyTier,
    agent_name: &str,
    kind: Option<&str>,
) -> NotificationPlan {
    match tier {
        UrgencyTier::Quiet => NotificationPlan::BadgeOnly,
        UrgencyTier::Soon => NotificationPlan::QuietPush {
            priority: NotificationPriority::Passive,
            sound: NotificationSound::Silent,
            summary: format_lock_screen_summary(agent_name, kind),
            live_activity: true,
        },
        UrgencyTier::Now => NotificationPlan::UrgentPush {
            priority: NotificationPriority::TimeSensitive,
            sound: NotificationSound::Default,
            haptic: true,
            summary: format_lock_screen_summary(agent_name, kind),
            live_activity: true,
        },
    }
}

/// Returns `true` when a `Now`-tier item is eligible for its single 30-minute follow-up nudge.
#[must_use]
pub fn should_send_nudge(
    tier: UrgencyTier,
    waiting_since: Timestamp,
    nudges_sent: u8,
    now: Timestamp,
) -> bool {
    tier == UrgencyTier::Now
        && nudges_sent < MAX_NOW_NUDGES
        && now.duration_since(waiting_since) >= NOW_NUDGE_AFTER
}

/// One waiting item considered by the 1-hour channel digest rollup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestItem {
    /// Stable deduplication key (e.g. `"approval:7"` or `"task:42"`).
    pub key: String,
    /// Urgency tier controlling ordering (`Now` pinned first).
    pub urgency: UrgencyTier,
    /// Agent attribution label.
    pub agent_name: String,
    /// Concise single-line item summary.
    pub title: String,
    /// When the item began waiting on the owner.
    pub waiting_since: Timestamp,
    /// Backing task id, when present.
    pub task_id: Option<TaskId>,
    /// Backing approval id, when present.
    pub approval_id: Option<ApprovalId>,
    /// Backing room id to open when tapped, when known.
    pub room_id: Option<RoomId>,
    /// Action label (`"Review"` or `"Open"`).
    pub action_label: String,
    /// Optional ask kind hint (`"choose"`, `"approve"`, `"do"`) used for Lock Screen nudge copy.
    pub ask_kind: Option<String>,
}

/// One formatted row inside a [`DigestRollup`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestRollupRow {
    /// Stable item key.
    pub key: String,
    /// Urgency tier.
    pub urgency: UrgencyTier,
    /// Agent display name.
    pub agent_name: String,
    /// Concise item title.
    pub title: String,
    /// Timestamp the item began waiting.
    pub waiting_since: Timestamp,
    /// Formatted wait age (`"<1m"`, `"12m"`, `"2h"`, `"3d"`).
    pub waiting_label: String,
    /// Backing task id, when present.
    pub task_id: Option<TaskId>,
    /// Backing approval id, when present.
    pub approval_id: Option<ApprovalId>,
    /// Backing room id, when known.
    pub room_id: Option<RoomId>,
    /// Action label (`"Review"` or `"Open"`).
    pub action_label: String,
}

/// Formatted 1-hour channel digest rollup card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestRollup {
    /// Concise header line (`"3 items waiting for you · 1h digest"`).
    pub header: String,
    /// Markdown summary posted as the message text.
    pub markdown: String,
    /// Ordered digest rows (`Now` first, then `Soon`, then `Quiet`; oldest first within tier).
    pub items: Vec<DigestRollupRow>,
}

/// Formats an elapsed wait duration concisely (`"<1m"`, `"12m"`, `"2h"`, `"3d"`).
#[must_use]
pub fn format_wait_label(waiting_since: Timestamp, now: Timestamp) -> String {
    let secs = now.duration_since(waiting_since).as_secs().max(0);
    if secs < 60 {
        "<1m".to_owned()
    } else if secs < 3_600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3_600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

/// Returns `true` when the 1-hour channel digest should be posted right now.
///
/// Never posts when `items` is empty, and rate-limits consecutive posts to at most once per
/// [`DIGEST_INTERVAL`].
#[must_use]
pub fn should_post_digest(
    items: &[DigestItem],
    last_posted_at: Option<Timestamp>,
    now: Timestamp,
) -> bool {
    if items.is_empty() {
        return false;
    }
    match last_posted_at {
        Some(prev) => now.duration_since(prev) >= DIGEST_INTERVAL,
        None => true,
    }
}

/// Builds a sorted 1-hour channel digest rollup card from `items`, returning `None` when empty.
#[must_use]
pub fn build_digest_rollup(items: &[DigestItem], now: Timestamp) -> Option<DigestRollup> {
    if items.is_empty() {
        return None;
    }
    let mut ordered: Vec<&DigestItem> = items.iter().collect();
    ordered.sort_by(|a, b| {
        b.urgency
            .cmp(&a.urgency)
            .then_with(|| a.waiting_since.cmp(&b.waiting_since))
            .then_with(|| a.key.cmp(&b.key))
    });
    let count = ordered.len();
    let header = if count == 1 {
        "1 item waiting for you · 1h digest".to_owned()
    } else {
        format!("{count} items waiting for you · 1h digest")
    };
    let mut lines = Vec::with_capacity(count + 1);
    lines.push(header.clone());
    let mut rows = Vec::with_capacity(count);
    for item in ordered {
        let waiting_label = format_wait_label(item.waiting_since, now);
        lines.push(format!(
            "- [{}] {} · {} · {}",
            item.urgency.label(),
            item.agent_name,
            item.title,
            waiting_label
        ));
        rows.push(DigestRollupRow {
            key: item.key.clone(),
            urgency: item.urgency,
            agent_name: item.agent_name.clone(),
            title: item.title.clone(),
            waiting_since: item.waiting_since,
            waiting_label,
            task_id: item.task_id,
            approval_id: item.approval_id,
            room_id: item.room_id,
            action_label: item.action_label.clone(),
        });
    }
    Some(DigestRollup {
        header,
        markdown: lines.join("\n"),
        items: rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(iso: &str) -> Timestamp {
        iso.parse().expect("valid timestamp")
    }

    #[test]
    fn classifies_approval_urgency_tiers() {
        let now = ts("2026-12-23T12:00:00Z");
        assert_eq!(
            classify_approval_urgency(ActionKind::Payment, None, Some(24_800), now),
            UrgencyTier::Now
        );
        assert_eq!(
            classify_approval_urgency(ActionKind::Deploy, None, None, now),
            UrgencyTier::Now
        );
        assert_eq!(
            classify_approval_urgency(ActionKind::Merge, None, None, now),
            UrgencyTier::Now
        );
        assert_eq!(
            classify_approval_urgency(
                ActionKind::Send,
                Some(ts("2026-12-23T14:00:00Z")),
                None,
                now
            ),
            UrgencyTier::Now
        );
        assert_eq!(
            classify_approval_urgency(
                ActionKind::Post,
                Some(ts("2026-12-25T12:00:00Z")),
                None,
                now
            ),
            UrgencyTier::Soon
        );
        assert_eq!(
            classify_approval_urgency(ActionKind::Other, None, None, now),
            UrgencyTier::Quiet
        );
    }

    #[test]
    fn classifies_ask_urgency_tiers() {
        assert_eq!(
            classify_ask_urgency(AskUrgencyInput {
                kind: Some("choose"),
                priority: 1,
                ..AskUrgencyInput::default()
            }),
            UrgencyTier::Now
        );
        assert_eq!(
            classify_ask_urgency(AskUrgencyInput {
                kind: Some("approve"),
                priority: 3,
                hard_deadline: true,
                decide_by_days: Some(3),
                ..AskUrgencyInput::default()
            }),
            UrgencyTier::Now
        );
        assert_eq!(
            classify_ask_urgency(AskUrgencyInput {
                kind: Some("choose"),
                priority: 3,
                blocks_active_work: true,
                decide_by_days: Some(3),
                ..AskUrgencyInput::default()
            }),
            UrgencyTier::Soon
        );
        assert_eq!(
            classify_ask_urgency(AskUrgencyInput {
                kind: Some("do"),
                priority: 3,
                decide_by_days: Some(14),
                ..AskUrgencyInput::default()
            }),
            UrgencyTier::Quiet
        );
        assert_eq!(
            classify_ask_urgency(AskUrgencyInput {
                kind: Some("approve"),
                priority: 1,
                paused: true,
                ..AskUrgencyInput::default()
            }),
            UrgencyTier::Quiet
        );
    }

    #[test]
    fn formats_lock_screen_summaries_and_notification_plans() {
        assert_eq!(
            format_lock_screen_summary("Designer", Some("choose")),
            "Designer needs a choice · 1 tap"
        );
        assert_eq!(
            format_lock_screen_summary("Lead", Some("approve")),
            "Lead needs an approval · 1 tap"
        );
        assert_eq!(
            format_lock_screen_summary("   ", None),
            "Assistant needs your input · 1 tap"
        );
        assert_eq!(
            initial_notification_plan(UrgencyTier::Quiet, "Maya", Some("choose")),
            NotificationPlan::BadgeOnly
        );
        assert_eq!(
            initial_notification_plan(UrgencyTier::Soon, "Designer", Some("choose")),
            NotificationPlan::QuietPush {
                priority: NotificationPriority::Passive,
                sound: NotificationSound::Silent,
                summary: "Designer needs a choice · 1 tap".to_owned(),
                live_activity: true,
            }
        );
        assert_eq!(
            initial_notification_plan(UrgencyTier::Now, "Lead", Some("approve")),
            NotificationPlan::UrgentPush {
                priority: NotificationPriority::TimeSensitive,
                sound: NotificationSound::Default,
                haptic: true,
                summary: "Lead needs an approval · 1 tap".to_owned(),
                live_activity: true,
            }
        );
    }

    #[test]
    fn enforces_single_30_minute_nudge_for_now_tier_only() {
        let asked = ts("2026-12-23T12:00:00Z");
        assert!(!should_send_nudge(
            UrgencyTier::Now,
            asked,
            0,
            ts("2026-12-23T12:29:59Z")
        ));
        assert!(should_send_nudge(
            UrgencyTier::Now,
            asked,
            0,
            ts("2026-12-23T12:30:00Z")
        ));
        assert!(!should_send_nudge(
            UrgencyTier::Now,
            asked,
            1,
            ts("2026-12-23T14:00:00Z")
        ));
        assert!(!should_send_nudge(
            UrgencyTier::Soon,
            asked,
            0,
            ts("2026-12-23T14:00:00Z")
        ));
        assert!(!should_send_nudge(
            UrgencyTier::Quiet,
            asked,
            0,
            ts("2026-12-23T14:00:00Z")
        ));
    }

    #[test]
    fn gates_and_sorts_hourly_digest_rollup() {
        let now = ts("2026-12-23T13:00:00Z");
        assert!(!should_post_digest(&[], None, now));
        assert_eq!(build_digest_rollup(&[], now), None);

        let items = vec![
            DigestItem {
                key: "task:3".to_owned(),
                urgency: UrgencyTier::Quiet,
                agent_name: "Maya".to_owned(),
                title: "Review Toronto note".to_owned(),
                waiting_since: ts("2026-12-23T12:19:00Z"),
                task_id: Some(TaskId::new(3)),
                approval_id: None,
                room_id: Some(RoomId::MAIN),
                action_label: "Open".to_owned(),
                ask_kind: Some("do".to_owned()),
            },
            DigestItem {
                key: "approval:1".to_owned(),
                urgency: UrgencyTier::Now,
                agent_name: "Lead".to_owned(),
                title: "Deploy billing fix".to_owned(),
                waiting_since: ts("2026-12-23T12:22:00Z"),
                task_id: None,
                approval_id: Some(ApprovalId::new(1)),
                room_id: Some(RoomId::MAIN),
                action_label: "Review".to_owned(),
                ask_kind: Some("approve".to_owned()),
            },
            DigestItem {
                key: "task:2".to_owned(),
                urgency: UrgencyTier::Soon,
                agent_name: "Designer".to_owned(),
                title: "Signup card theme".to_owned(),
                waiting_since: ts("2026-12-23T12:48:00Z"),
                task_id: Some(TaskId::new(2)),
                approval_id: None,
                room_id: Some(RoomId::MAIN),
                action_label: "Open".to_owned(),
                ask_kind: Some("choose".to_owned()),
            },
        ];

        assert!(should_post_digest(&items, None, now));
        assert!(!should_post_digest(
            &items,
            Some(ts("2026-12-23T12:00:01Z")),
            now
        ));
        assert!(should_post_digest(
            &items,
            Some(ts("2026-12-23T12:00:00Z")),
            now
        ));

        let rollup = build_digest_rollup(&items, now).expect("digest");
        assert_eq!(rollup.header, "3 items waiting for you · 1h digest");
        assert_eq!(rollup.items[0].key, "approval:1");
        assert_eq!(rollup.items[1].key, "task:2");
        assert_eq!(rollup.items[2].key, "task:3");
        assert!(
            rollup
                .markdown
                .contains("[Now] Lead · Deploy billing fix · 38m")
        );
        assert!(
            rollup
                .markdown
                .contains("[Soon] Designer · Signup card theme · 12m")
        );
        assert!(
            rollup
                .markdown
                .contains("[Quiet] Maya · Review Toronto note · 41m")
        );
    }
}
