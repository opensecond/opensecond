//! Pure Needs You urgency-tier classification, cooldown/nudge policy, Lock Screen phrasing, and
//! 1-hour channel digest rollup rules (zero I/O, explicit timestamps).

use std::collections::{BTreeMap, BTreeSet};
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

/// Maximum number of items rendered inside one 1-hour channel digest rollup card.
pub const MAX_DIGEST_ITEMS: usize = 5;

/// Age beyond which waiting asks without a live imminent hard deadline downgrade to
/// [`UrgencyTier::Quiet`].
pub const STALE_ASK_AGE: SignedDuration = SignedDuration::from_hours(14 * 24);

/// Action prefix emitted by legacy start-deadline escalations (never owner-facing).
pub const SYSTEM_START_FAILURE_ACTION_PREFIX: &str = "Fix start failure on ";

/// Context string emitted by legacy start-deadline escalations (never owner-facing).
pub const SYSTEM_START_FAILURE_CONTEXT: &str = "Escalated automatically after failing to start.";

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

/// Returns `true` when an ask has a live external hard deadline due today or tomorrow.
#[must_use]
pub const fn has_live_imminent_hard_deadline(
    hard_deadline: bool,
    decide_by_days: Option<i64>,
) -> bool {
    hard_deadline && matches!(decide_by_days, Some(0..=1))
}

/// Returns `true` when `waiting_age` strictly exceeds [`STALE_ASK_AGE`] (14 days).
#[must_use]
pub fn is_stale_ask_age(waiting_age: SignedDuration) -> bool {
    waiting_age > STALE_ASK_AGE
}

/// Downgrades `tier` to [`UrgencyTier::Quiet`] when `waiting_age` exceeds [`STALE_ASK_AGE`]
/// without a live imminent hard deadline.
#[must_use]
pub fn apply_stale_age_downgrade(
    tier: UrgencyTier,
    waiting_age: Option<SignedDuration>,
    hard_deadline: bool,
    decide_by_days: Option<i64>,
) -> UrgencyTier {
    if waiting_age.is_some_and(is_stale_ask_age)
        && !has_live_imminent_hard_deadline(hard_deadline, decide_by_days)
    {
        UrgencyTier::Quiet
    } else {
        tier
    }
}

/// Classifies the urgency tier of a pending approval request, downgrading approvals older than
/// [`STALE_ASK_AGE`] to [`UrgencyTier::Quiet`] unless expiring within [`EXPIRING_SOON_WINDOW`].
#[must_use]
pub fn effective_approval_urgency(
    kind: ActionKind,
    created_at: Timestamp,
    expires_at: Option<Timestamp>,
    amount_cents: Option<u64>,
    now: Timestamp,
) -> UrgencyTier {
    let base = classify_approval_urgency(kind, expires_at, amount_cents, now);
    let live_imminent =
        expires_at.is_some_and(|exp| exp > now && exp.duration_since(now) <= EXPIRING_SOON_WINDOW);
    if is_stale_ask_age(now.duration_since(created_at)) && !live_imminent {
        UrgencyTier::Quiet
    } else {
        base
    }
}

/// Returns `true` when an ask's action or context matches a legacy system start-failure
/// escalation that must never surface in the owner's Needs You queue or digest.
#[must_use]
pub fn is_system_start_failure_ask(action: Option<&str>, context: Option<&str>) -> bool {
    let action_matches = action.map(str::trim).is_some_and(|text| {
        text.len() >= SYSTEM_START_FAILURE_ACTION_PREFIX.len()
            && text.is_char_boundary(SYSTEM_START_FAILURE_ACTION_PREFIX.len())
            && text[..SYSTEM_START_FAILURE_ACTION_PREFIX.len()]
                .eq_ignore_ascii_case(SYSTEM_START_FAILURE_ACTION_PREFIX)
    });
    let context_matches = context
        .map(str::trim)
        .is_some_and(|text| text.eq_ignore_ascii_case(SYSTEM_START_FAILURE_CONTEXT));
    action_matches || context_matches
}

/// Parses the first task key in `text` that begins at a word boundary.
#[must_use]
pub fn named_task_key(text: &str) -> Option<i64> {
    let prefix = crate::task::wire::KEY_PREFIX;
    let mut from = 0;
    while let Some(at) = text[from..].find(prefix) {
        let start = from + at;
        let before = text[..start].chars().next_back();
        let digits: String = text[start + prefix.len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if !before.is_some_and(|c| c.is_alphanumeric() || c == '_') && !digits.is_empty() {
            return digits.parse().ok();
        }
        from = start + prefix.len();
    }
    None
}

/// Normalizes ask text for deduplication by collapsing whitespace, lowercasing, and trimming
/// surrounding ASCII punctuation.
#[must_use]
pub fn normalize_ask_text(raw: &str) -> String {
    let collapsed = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    collapsed
        .trim_matches(|c: char| matches!(c, '?' | '!' | '.' | ':' | ';' | ',' | '-' | '\'' | '"'))
        .trim()
        .to_owned()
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
    /// How long the ask has been waiting on the owner, when known.
    pub waiting_age: Option<SignedDuration>,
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
    let base = if input.priority == 1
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
    };
    apply_stale_age_downgrade(
        base,
        input.waiting_age,
        input.hard_deadline,
        input.decide_by_days,
    )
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
    /// Optional explicit live deadline (e.g. approval expiry or task deadline; never an
    /// auto-generated soft default).
    pub deadline: Option<Timestamp>,
    /// Whether the item carries a live imminent hard deadline immune to stale-age downgrade.
    pub has_live_imminent_hard_deadline: bool,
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
    /// Total deduplicated eligible items before applying [`MAX_DIGEST_ITEMS`].
    pub total_count: usize,
    /// Number of additional items omitted beyond [`MAX_DIGEST_ITEMS`].
    pub overflow_count: usize,
    /// Ordered digest rows capped at [`MAX_DIGEST_ITEMS`] (`Now` first, then `Soon`, then
    /// `Quiet`; soonest live deadline first, then newest waiting timestamp).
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

/// Filters out system start-failure escalations, applies stale-age downgrade, collapses task asks
/// superseded by pending approvals, sorts by urgency -> soonest live deadline -> newest, and
/// deduplicates repeated entries.
#[must_use]
pub fn prepare_digest_items(items: &[DigestItem], now: Timestamp) -> Vec<DigestItem> {
    let mut filtered: Vec<DigestItem> = Vec::with_capacity(items.len());
    let mut task_max_urgency: BTreeMap<TaskId, UrgencyTier> = BTreeMap::new();
    let mut approval_tasks: BTreeSet<TaskId> = BTreeSet::new();
    for raw in items {
        if is_system_start_failure_ask(Some(&raw.title), None) {
            continue;
        }
        let mut item = raw.clone();
        if is_stale_ask_age(now.duration_since(item.waiting_since))
            && !item.has_live_imminent_hard_deadline
        {
            item.urgency = UrgencyTier::Quiet;
        }
        if item.deadline.is_some_and(|d| d < now) {
            item.deadline = None;
        }
        if let Some(tid) = item.task_id {
            task_max_urgency
                .entry(tid)
                .and_modify(|cur| *cur = (*cur).max(item.urgency))
                .or_insert(item.urgency);
            if item.approval_id.is_some() {
                approval_tasks.insert(tid);
            }
        }
        filtered.push(item);
    }

    let mut collapsed: Vec<DigestItem> = filtered
        .into_iter()
        .filter(|item| {
            item.approval_id.is_some()
                || item
                    .task_id
                    .is_none_or(|tid| !approval_tasks.contains(&tid))
        })
        .map(|mut item| {
            if item.approval_id.is_some()
                && let Some(tid) = item.task_id
                && let Some(&max_tier) = task_max_urgency.get(&tid)
            {
                item.urgency = item.urgency.max(max_tier);
            }
            item
        })
        .collect();

    collapsed.sort_by(|a, b| {
        b.urgency
            .cmp(&a.urgency)
            .then_with(|| a.deadline.is_none().cmp(&b.deadline.is_none()))
            .then_with(|| a.deadline.cmp(&b.deadline))
            .then_with(|| b.waiting_since.cmp(&a.waiting_since))
            .then_with(|| b.approval_id.is_some().cmp(&a.approval_id.is_some()))
            .then_with(|| a.key.cmp(&b.key))
    });

    let mut seen_keys: BTreeSet<String> = BTreeSet::new();
    let mut seen_approvals: BTreeSet<ApprovalId> = BTreeSet::new();
    let mut seen_task_asks: BTreeSet<TaskId> = BTreeSet::new();
    let mut seen_content: BTreeSet<(String, String)> = BTreeSet::new();
    let mut deduped = Vec::with_capacity(collapsed.len());
    for item in collapsed {
        if !seen_keys.insert(item.key.clone()) {
            continue;
        }
        if let Some(approval_id) = item.approval_id
            && !seen_approvals.insert(approval_id)
        {
            continue;
        }
        if item.approval_id.is_none()
            && let Some(task_id) = item.task_id
            && !seen_task_asks.insert(task_id)
        {
            continue;
        }
        let norm_title = normalize_ask_text(&item.title);
        if !norm_title.is_empty()
            && !seen_content.insert((normalize_ask_text(&item.agent_name), norm_title))
        {
            continue;
        }
        deduped.push(item);
    }
    deduped
}

/// Returns `true` when the 1-hour channel digest should be posted right now.
///
/// Never posts when no eligible items remain after filtering and deduplication, and rate-limits
/// consecutive posts to at most once per [`DIGEST_INTERVAL`].
#[must_use]
pub fn should_post_digest(
    items: &[DigestItem],
    last_posted_at: Option<Timestamp>,
    now: Timestamp,
) -> bool {
    if prepare_digest_items(items, now).is_empty() {
        return false;
    }
    match last_posted_at {
        Some(prev) => now.duration_since(prev) >= DIGEST_INTERVAL,
        None => true,
    }
}

/// Builds a sorted, deduplicated, capped 1-hour channel digest rollup card from `items`,
/// returning `None` when no eligible items remain.
#[must_use]
pub fn build_digest_rollup(items: &[DigestItem], now: Timestamp) -> Option<DigestRollup> {
    let prepared = prepare_digest_items(items, now);
    if prepared.is_empty() {
        return None;
    }
    let total_count = prepared.len();
    let shown = total_count.min(MAX_DIGEST_ITEMS);
    let overflow_count = total_count.saturating_sub(shown);
    let header = if total_count == 1 {
        "1 item waiting for you · 1h digest".to_owned()
    } else {
        format!("{total_count} items waiting for you · 1h digest")
    };
    let mut lines = Vec::with_capacity(shown + 2);
    lines.push(header.clone());
    let mut rows = Vec::with_capacity(shown);
    for item in prepared.into_iter().take(shown) {
        let waiting_label = format_wait_label(item.waiting_since, now);
        lines.push(format!(
            "- [{}] {} · {} · {}",
            item.urgency.label(),
            item.agent_name,
            item.title,
            waiting_label
        ));
        rows.push(DigestRollupRow {
            key: item.key,
            urgency: item.urgency,
            agent_name: item.agent_name,
            title: item.title,
            waiting_since: item.waiting_since,
            waiting_label,
            task_id: item.task_id,
            approval_id: item.approval_id,
            room_id: item.room_id,
            action_label: item.action_label,
        });
    }
    if overflow_count > 0 {
        lines.push(format!("+{overflow_count} more in Needs you"));
    }
    Some(DigestRollup {
        header,
        markdown: lines.join("\n"),
        total_count,
        overflow_count,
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
                deadline: None,
                has_live_imminent_hard_deadline: false,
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
                deadline: None,
                has_live_imminent_hard_deadline: false,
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
                deadline: None,
                has_live_imminent_hard_deadline: false,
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
        assert_eq!(rollup.total_count, 3);
        assert_eq!(rollup.overflow_count, 0);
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

    fn digest_item(
        key: &str,
        urgency: UrgencyTier,
        agent_name: &str,
        title: &str,
        waiting_since: Timestamp,
    ) -> DigestItem {
        DigestItem {
            key: key.to_owned(),
            urgency,
            agent_name: agent_name.to_owned(),
            title: title.to_owned(),
            waiting_since,
            task_id: None,
            approval_id: None,
            room_id: Some(RoomId::MAIN),
            action_label: "Open".to_owned(),
            ask_kind: Some("choose".to_owned()),
            deadline: None,
            has_live_imminent_hard_deadline: false,
        }
    }

    #[test]
    fn caps_digest_at_five_items_with_overflow_summary_and_priority_ordering() {
        let now = ts("2026-12-23T13:00:00Z");
        let mut items = Vec::new();
        for idx in 1..=50_i64 {
            let tier = match idx {
                1..=3 => UrgencyTier::Now,
                4..=20 => UrgencyTier::Soon,
                _ => UrgencyTier::Quiet,
            };
            let waiting_since = now - SignedDuration::from_mins(idx * 5);
            let mut item = digest_item(
                &format!("task:{idx}"),
                tier,
                "Assistant",
                &format!("Decision {idx}"),
                waiting_since,
            );
            item.task_id = Some(TaskId::new(idx));
            if idx == 2 {
                item.deadline = Some(now + SignedDuration::from_hours(2));
            } else if idx == 3 {
                item.deadline = Some(now + SignedDuration::from_hours(1));
            } else if idx == 1 {
                // Expired deadline should not outrank live deadlines.
                item.deadline = Some(now - SignedDuration::from_hours(1));
            }
            items.push(item);
        }

        let rollup = build_digest_rollup(&items, now).expect("digest");
        assert_eq!(rollup.total_count, 50);
        assert_eq!(rollup.overflow_count, 45);
        assert_eq!(rollup.items.len(), 5);
        assert_eq!(rollup.header, "50 items waiting for you · 1h digest");
        assert_eq!(
            rollup
                .items
                .iter()
                .map(|r| r.key.as_str())
                .collect::<Vec<_>>(),
            vec!["task:3", "task:2", "task:1", "task:4", "task:5"],
            "orders by urgency, then soonest live deadline, then newest waiting timestamp"
        );
        assert_eq!(
            rollup.markdown.lines().last(),
            Some("+45 more in Needs you")
        );

        let exact_five: Vec<DigestItem> = items.into_iter().take(5).collect();
        let exact_rollup = build_digest_rollup(&exact_five, now).expect("digest");
        assert_eq!(exact_rollup.total_count, 5);
        assert_eq!(exact_rollup.overflow_count, 0);
        assert_eq!(exact_rollup.items.len(), 5);
        assert!(!exact_rollup.markdown.contains("more in Needs you"));
    }

    #[test]
    fn downgrades_stale_asks_and_approvals_over_14_days_to_quiet() {
        let now = ts("2026-12-23T12:00:00Z");

        // 14 days exact stays elevated; 14d + 1s, 15d, and 53d downgrade to Quiet.
        assert_eq!(
            classify_ask_urgency(AskUrgencyInput {
                kind: Some("choose"),
                priority: 2,
                waiting_age: Some(SignedDuration::from_hours(14 * 24)),
                ..AskUrgencyInput::default()
            }),
            UrgencyTier::Soon
        );
        for age in [
            SignedDuration::from_hours(14 * 24) + SignedDuration::from_secs(1),
            SignedDuration::from_hours(15 * 24),
            SignedDuration::from_hours(53 * 24),
        ] {
            assert_eq!(
                classify_ask_urgency(AskUrgencyInput {
                    kind: Some("approve"),
                    priority: 1,
                    waiting_age: Some(age),
                    ..AskUrgencyInput::default()
                }),
                UrgencyTier::Quiet
            );
            assert_eq!(
                apply_stale_age_downgrade(UrgencyTier::Now, Some(age), false, Some(0)),
                UrgencyTier::Quiet
            );
            assert_eq!(
                apply_stale_age_downgrade(UrgencyTier::Now, Some(age), true, Some(-5)),
                UrgencyTier::Quiet
            );
            assert_eq!(
                apply_stale_age_downgrade(UrgencyTier::Now, Some(age), true, Some(0)),
                UrgencyTier::Now
            );
            assert_eq!(
                apply_stale_age_downgrade(UrgencyTier::Now, Some(age), true, Some(1)),
                UrgencyTier::Now
            );
            assert_eq!(
                apply_stale_age_downgrade(UrgencyTier::Now, Some(age), true, Some(2)),
                UrgencyTier::Quiet
            );
        }

        // Approvals older than 14d downgrade unless expiring within 4h in the future.
        assert_eq!(
            effective_approval_urgency(
                ActionKind::Deploy,
                now - SignedDuration::from_hours(15 * 24),
                None,
                None,
                now
            ),
            UrgencyTier::Quiet
        );
        assert_eq!(
            effective_approval_urgency(
                ActionKind::Send,
                now - SignedDuration::from_hours(53 * 24),
                Some(now + SignedDuration::from_hours(2)),
                None,
                now
            ),
            UrgencyTier::Now
        );
        assert_eq!(
            effective_approval_urgency(
                ActionKind::Send,
                now - SignedDuration::from_hours(15 * 24),
                Some(now - SignedDuration::from_hours(1)),
                None,
                now
            ),
            UrgencyTier::Quiet
        );

        let mut stale = digest_item(
            "task:15",
            UrgencyTier::Soon,
            "Assistant",
            "Old open question",
            now - SignedDuration::from_hours(15 * 24),
        );
        let mut stale_imminent = digest_item(
            "task:16",
            UrgencyTier::Now,
            "Assistant",
            "Hard deadline tomorrow",
            now - SignedDuration::from_hours(53 * 24),
        );
        stale_imminent.has_live_imminent_hard_deadline = true;
        let rollup = build_digest_rollup(&[stale.clone(), stale_imminent], now).expect("digest");
        assert_eq!(rollup.items[0].key, "task:16");
        assert_eq!(rollup.items[0].urgency, UrgencyTier::Now);
        assert_eq!(rollup.items[1].key, "task:15");
        assert_eq!(rollup.items[1].urgency, UrgencyTier::Quiet);
        stale.waiting_since = now - SignedDuration::from_hours(53 * 24);
        assert_eq!(
            build_digest_rollup(&[stale], now).unwrap().items[0].urgency,
            UrgencyTier::Quiet
        );
    }

    #[test]
    fn filters_system_start_failure_asks_and_deduplicates_items() {
        let now = ts("2026-12-23T13:00:00Z");
        assert!(is_system_start_failure_ask(
            Some("Fix start failure on T-42"),
            None
        ));
        assert!(is_system_start_failure_ask(
            Some("  fix start failure on T-7  "),
            None
        ));
        assert!(is_system_start_failure_ask(
            Some("Retry job"),
            Some("Escalated automatically after failing to start.")
        ));
        assert!(!is_system_start_failure_ask(
            Some("Approve release"),
            Some("Ready to ship.")
        ));

        let system_only = vec![digest_item(
            "task:99",
            UrgencyTier::Now,
            "Assistant",
            "Fix start failure on T-99",
            now - SignedDuration::from_mins(5),
        )];
        assert!(!should_post_digest(&system_only, None, now));
        assert_eq!(build_digest_rollup(&system_only, now), None);

        let mut task_with_approval = digest_item(
            "task:10",
            UrgencyTier::Now,
            "Lead",
            "Approve deploy",
            now - SignedDuration::from_mins(20),
        );
        task_with_approval.task_id = Some(TaskId::new(10));
        let mut approval_a = digest_item(
            "approval:1",
            UrgencyTier::Soon,
            "Lead",
            "Deploy API?",
            now - SignedDuration::from_mins(10),
        );
        approval_a.task_id = Some(TaskId::new(10));
        approval_a.approval_id = Some(ApprovalId::new(1));
        let mut approval_b = digest_item(
            "approval:2",
            UrgencyTier::Soon,
            "Lead",
            "Post release note",
            now - SignedDuration::from_mins(5),
        );
        approval_b.task_id = Some(TaskId::new(10));
        approval_b.approval_id = Some(ApprovalId::new(2));
        let approval_a_dup = approval_a.clone();
        let mut approval_a_same_id = approval_a.clone();
        approval_a_same_id.key = "approval:1-copy".to_owned();
        approval_a_same_id.title = "Different title same id".to_owned();

        let dup_task_1 = digest_item(
            "task:21",
            UrgencyTier::Soon,
            "Designer",
            "  Pick card theme?! ",
            now - SignedDuration::from_mins(15),
        );
        let dup_task_2 = digest_item(
            "task:22",
            UrgencyTier::Quiet,
            "designer",
            "pick card theme.",
            now - SignedDuration::from_mins(30),
        );

        let prepared = prepare_digest_items(
            &[
                system_only[0].clone(),
                task_with_approval,
                approval_a,
                approval_b,
                approval_a_dup,
                approval_a_same_id,
                dup_task_1,
                dup_task_2,
            ],
            now,
        );
        assert_eq!(
            prepared.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(),
            vec!["approval:2", "approval:1", "task:21"]
        );
        assert_eq!(prepared[0].urgency, UrgencyTier::Now);
        assert_eq!(prepared[1].urgency, UrgencyTier::Now);
    }
}
