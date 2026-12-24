//! Pure zero-I/O domain rules for Group Info, cross-Space Guest classification, per-member
//! history visibility cutoffs, system event pill wording, live Agent availability, and `@mention`
//! candidate grouping/filtering.

use jiff::Timestamp;

use crate::agents::{Agent, PrincipalKind};
use crate::ids::{MessageId, SpaceId};
use crate::message::Message;
use crate::scope::{ParticipationMode, ScopeLifetime, ScopeRole};
use crate::space::SpaceKind;
use crate::wire::wire_enum;

/// Maximum Unicode scalar values allowed in an editable group brief.
pub const GROUP_BRIEF_MAX_CHARS: usize = 2_000;

wire_enum! {
    /// Live availability state shown on Group Info and Agent Info headers.
    pub enum AgentAvailabilityStatus {
        /// Enabled and ready to respond immediately.
        Active = "active",
        /// Actively executing a live turn or running bounded thread.
        Busy = "busy",
        /// Enabled but paused on an escalation, pending approval, or budget hard brake.
        Idle = "idle",
        /// Disabled or archived.
        Offline = "offline",
    }
}

/// Validates and trims an editable group brief.
///
/// Empty/whitespace-only input clears the brief (`Ok(None)`). Rejects text longer than
/// [`GROUP_BRIEF_MAX_CHARS`] characters or control characters other than `\n` and `\t`.
///
/// # Errors
///
/// Static human-readable reason when validation fails.
pub fn validate_group_brief(raw: &str) -> Result<Option<String>, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > GROUP_BRIEF_MAX_CHARS {
        return Err("Group brief cannot exceed 2000 characters.");
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() && ch != '\n' && ch != '\t')
    {
        return Err("Group brief cannot contain control characters.");
    }
    Ok(Some(trimmed.to_owned()))
}

/// Returns `true` when adding `agent` into a Scope owned by `scope_space` (`scope_space_kind`)
/// makes `agent` a cross-Space Guest.
///
/// The non-external default assistant (`main`) belongs across owner-managed `Personal` and
/// `Shared` Spaces, never `Agent` pseudo-spaces.
#[must_use]
pub fn is_cross_space_guest(
    agent: &Agent,
    scope_space: SpaceId,
    scope_space_kind: SpaceKind,
) -> bool {
    if agent.home_space == scope_space {
        return false;
    }
    let chief_in_owned_space = agent.id.is_main()
        && agent.principal_kind != PrincipalKind::ExternalPrincipal
        && matches!(scope_space_kind, SpaceKind::Personal | SpaceKind::Shared);
    !chief_in_owned_space
}

/// Selects the persisted [`ScopeRole`] when joining a Scope of `lifetime`.
#[must_use]
pub const fn role_for_group_join(lifetime: ScopeLifetime, is_guest: bool) -> ScopeRole {
    match (lifetime, is_guest) {
        (ScopeLifetime::Ongoing, true) => ScopeRole::ChannelGuest,
        (ScopeLifetime::Bounded, true) => ScopeRole::ThreadGuest,
        _ => ScopeRole::Member,
    }
}

/// Default participation mode for agents joining a group channel.
#[must_use]
pub const fn default_participation_mode() -> ParticipationMode {
    ParticipationMode::Smart
}

/// Default past-history sharing setting on join: `true` for same-Space agents, `false` for
/// cross-Space Guests.
#[must_use]
pub const fn default_share_past_messages(is_guest: bool) -> bool {
    !is_guest
}

/// Effective message-id cutoff enforced for a member: `Some(cutoff)` when history sharing is off,
/// `None` when past messages are shared.
#[must_use]
pub const fn effective_history_cutoff(
    share_past_messages: bool,
    history_cutoff_message_id: Option<MessageId>,
) -> Option<MessageId> {
    if share_past_messages {
        None
    } else {
        history_cutoff_message_id
    }
}

/// Filters `messages` to those a member may read under its `share_past_messages` setting.
///
/// When `share_past_messages` is `true`, every message is visible. When `false`, messages with
/// `id <= history_cutoff_message_id` are hidden; if no cutoff message id was captured, messages
/// strictly older than `joined_at` are hidden.
#[must_use]
pub fn filter_visible_history(
    messages: &[Message],
    share_past_messages: bool,
    history_cutoff_message_id: Option<MessageId>,
    joined_at: Timestamp,
) -> Vec<&Message> {
    if share_past_messages {
        return messages.iter().collect();
    }
    match history_cutoff_message_id {
        Some(cutoff) => messages.iter().filter(|msg| msg.id > cutoff).collect(),
        None => messages
            .iter()
            .filter(|msg| msg.created_at >= joined_at)
            .collect(),
    }
}

/// Centered system event pill text when a member is added to a group.
#[must_use]
pub fn format_member_added_pill(
    agent_name: &str,
    is_guest: bool,
    share_past_messages: bool,
) -> String {
    let history = if share_past_messages {
        "sees this group's history"
    } else {
        "sees messages from now on"
    };
    if is_guest {
        format!("You added {agent_name} as Guest · {history}")
    } else {
        format!("You added {agent_name} · {history}")
    }
}

/// Centered system event pill text when a member is removed from a group.
#[must_use]
pub fn format_member_removed_pill(agent_name: &str) -> String {
    format!("You removed {agent_name}")
}

/// Centered system event pill text when a member's participation mode changes.
#[must_use]
pub fn format_mode_changed_pill(agent_name: &str, mode: ParticipationMode) -> String {
    format!("{agent_name} switched to {}", mode.display_label())
}

/// Centered system event pill text when a member's past-history sharing toggle changes.
#[must_use]
pub fn format_history_sharing_changed_pill(agent_name: &str, share_past_messages: bool) -> String {
    if share_past_messages {
        format!("{agent_name} can now see past messages")
    } else {
        format!("{agent_name} now sees messages from join onward")
    }
}

/// Derives an agent's live availability status from runtime flags.
#[must_use]
pub const fn derive_agent_availability(
    enabled: bool,
    has_live_turn: bool,
    running_threads: u32,
    has_escalation_or_hard_brake: bool,
) -> AgentAvailabilityStatus {
    if !enabled {
        return AgentAvailabilityStatus::Offline;
    }
    if has_live_turn || running_threads > 0 {
        return AgentAvailabilityStatus::Busy;
    }
    if has_escalation_or_hard_brake {
        return AgentAvailabilityStatus::Idle;
    }
    AgentAvailabilityStatus::Active
}

/// Sortable metadata used by [`filter_and_partition_mention_candidates`].
pub trait MentionCandidateItem {
    /// Agent id slug.
    fn agent_id(&self) -> &str;
    /// Display name.
    fn display_name(&self) -> &str;
    /// Optional concise role label.
    fn role_label(&self) -> Option<&str>;
    /// Home Space display name.
    fn home_space_name(&self) -> &str;
    /// Whether the candidate is already in the group.
    fn in_group(&self) -> bool;
    /// Whether adding the candidate would join it as a cross-Space Guest.
    fn is_cross_space_guest(&self) -> bool;
    /// Participation mode (used for ordering `in_group` members).
    fn participation_mode(&self) -> ParticipationMode;
}

const fn mode_sort_rank(mode: ParticipationMode) -> u8 {
    match mode {
        ParticipationMode::Lead => 0,
        ParticipationMode::Smart => 1,
        ParticipationMode::MentionOnly => 2,
    }
}

/// Filters `@mention` candidates by optional case-insensitive substring `query` and partitions
/// them into `(in_group, can_add)`.
///
/// `in_group` orders by `Lead -> Smart -> @only -> display_name`.
/// `can_add` orders same-Space teammates before cross-Space Guests, then by `display_name`.
#[must_use]
pub fn filter_and_partition_mention_candidates<T: MentionCandidateItem>(
    query: Option<&str>,
    candidates: Vec<T>,
) -> (Vec<T>, Vec<T>) {
    let needle = query
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_lowercase);
    let mut in_group = Vec::new();
    let mut can_add = Vec::new();
    for item in candidates {
        if let Some(ref q) = needle {
            let matches_id = item.agent_id().to_lowercase().contains(q);
            let matches_name = item.display_name().to_lowercase().contains(q);
            let matches_role = item
                .role_label()
                .is_some_and(|r| r.to_lowercase().contains(q));
            let matches_space = item.home_space_name().to_lowercase().contains(q);
            if !matches_id && !matches_name && !matches_role && !matches_space {
                continue;
            }
        }
        if item.in_group() {
            in_group.push(item);
        } else {
            can_add.push(item);
        }
    }
    in_group.sort_by(|a, b| {
        mode_sort_rank(a.participation_mode())
            .cmp(&mode_sort_rank(b.participation_mode()))
            .then_with(|| {
                a.display_name()
                    .to_lowercase()
                    .cmp(&b.display_name().to_lowercase())
            })
    });
    can_add.sort_by(|a, b| {
        a.is_cross_space_guest()
            .cmp(&b.is_cross_space_guest())
            .then_with(|| {
                a.display_name()
                    .to_lowercase()
                    .cmp(&b.display_name().to_lowercase())
            })
    });
    (in_group, can_add)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RoomId;
    use crate::agents::AgentId;
    use crate::message::Author;

    fn test_agent(id: &str, home_space: i64, principal_kind: PrincipalKind) -> Agent {
        Agent {
            id: AgentId::parse(id).unwrap(),
            name: id.to_owned(),
            role: None,
            persona: None,
            principal: "owner".to_owned(),
            dm_room_id: Some(RoomId::new(10 + home_space)),
            project: None,
            spend_cap: None,
            enabled: true,
            worker_shell: false,
            home_space: SpaceId::new(home_space),
            principal_kind,
            reports_to: None,
            budget_limit_cents: None,
            budget_spent_cents: 0,
            visibility_mode: crate::agents::VisibilityMode::Auto,
            escalation_policy: crate::agents::EscalationPolicy::OneHop,
            escalation_note: None,
            max_concurrent_threads: crate::agents::DEFAULT_MAX_CONCURRENT_THREADS,
            notification_mode: crate::room_notifications::NotificationMode::All,
        }
    }

    fn msg(id: i64, secs: i64, text: &str) -> Message {
        Message {
            id: MessageId::new(id),
            room: RoomId::new(2),
            author: Author::User,
            text: text.to_owned(),
            created_at: Timestamp::from_second(secs).unwrap(),
            reply_to: None,
            author_agent_id: None,
            hop: 0,
            run_id: None,
        }
    }

    struct StubCandidate {
        id: &'static str,
        name: &'static str,
        role: Option<&'static str>,
        space: &'static str,
        in_group: bool,
        guest: bool,
        mode: ParticipationMode,
    }

    impl MentionCandidateItem for StubCandidate {
        fn agent_id(&self) -> &str {
            self.id
        }
        fn display_name(&self) -> &str {
            self.name
        }
        fn role_label(&self) -> Option<&str> {
            self.role
        }
        fn home_space_name(&self) -> &str {
            self.space
        }
        fn in_group(&self) -> bool {
            self.in_group
        }
        fn is_cross_space_guest(&self) -> bool {
            self.guest
        }
        fn participation_mode(&self) -> ParticipationMode {
            self.mode
        }
    }

    #[test]
    fn validates_group_brief() {
        assert_eq!(validate_group_brief("   \n\t "), Ok(None));
        assert_eq!(
            validate_group_brief("  Ship Q2 launch assets\nKeep QA crisp.  "),
            Ok(Some("Ship Q2 launch assets\nKeep QA crisp.".to_owned()))
        );
        assert!(validate_group_brief(&"a".repeat(GROUP_BRIEF_MAX_CHARS)).is_ok());
        assert!(validate_group_brief(&"a".repeat(GROUP_BRIEF_MAX_CHARS + 1)).is_err());
        assert!(validate_group_brief("bad\u{0007}brief").is_err());
    }

    #[test]
    fn classifies_cross_space_guests_and_defaults() {
        let main = Agent::main();
        let theo = test_agent("theo", 2, PrincipalKind::InternalSpecialist);
        let eli = test_agent("eli", 1, PrincipalKind::InternalSpecialist);
        let ext = test_agent("liaison", 3, PrincipalKind::ExternalPrincipal);

        assert!(!is_cross_space_guest(
            &main,
            SpaceId::new(2),
            SpaceKind::Shared
        ));
        assert!(is_cross_space_guest(
            &main,
            SpaceId::new(4),
            SpaceKind::Agent
        ));
        assert!(!is_cross_space_guest(
            &theo,
            SpaceId::new(2),
            SpaceKind::Shared
        ));
        assert!(is_cross_space_guest(
            &eli,
            SpaceId::new(2),
            SpaceKind::Shared
        ));
        assert!(is_cross_space_guest(
            &ext,
            SpaceId::new(2),
            SpaceKind::Shared
        ));

        assert_eq!(
            role_for_group_join(ScopeLifetime::Ongoing, true),
            ScopeRole::ChannelGuest
        );
        assert_eq!(
            role_for_group_join(ScopeLifetime::Bounded, true),
            ScopeRole::ThreadGuest
        );
        assert_eq!(
            role_for_group_join(ScopeLifetime::Ongoing, false),
            ScopeRole::Member
        );
        assert_eq!(default_participation_mode(), ParticipationMode::Smart);
        assert!(default_share_past_messages(false));
        assert!(!default_share_past_messages(true));
    }

    #[test]
    fn enforces_history_cutoff_with_id_and_timestamp_fallback() {
        let msgs = vec![
            msg(1, 100, "before-1"),
            msg(2, 200, "before-2"),
            msg(3, 300, "after-1"),
            msg(4, 400, "after-2"),
        ];
        assert_eq!(
            filter_visible_history(
                &msgs,
                true,
                Some(MessageId::new(2)),
                Timestamp::from_second(250).unwrap()
            )
            .len(),
            4
        );
        assert_eq!(
            effective_history_cutoff(true, Some(MessageId::new(2))),
            None
        );
        assert_eq!(
            effective_history_cutoff(false, Some(MessageId::new(2))),
            Some(MessageId::new(2))
        );
        let with_cutoff: Vec<i64> = filter_visible_history(
            &msgs,
            false,
            Some(MessageId::new(2)),
            Timestamp::from_second(500).unwrap(),
        )
        .into_iter()
        .map(|m| m.id.get())
        .collect();
        assert_eq!(with_cutoff, vec![3, 4]);

        let by_time: Vec<i64> =
            filter_visible_history(&msgs, false, None, Timestamp::from_second(300).unwrap())
                .into_iter()
                .map(|m| m.id.get())
                .collect();
        assert_eq!(by_time, vec![3, 4]);
    }

    #[test]
    fn formats_system_event_pills_and_availability() {
        assert_eq!(
            format_member_added_pill("Theo", false, true),
            "You added Theo · sees this group's history"
        );
        assert_eq!(
            format_member_added_pill("Theo", false, false),
            "You added Theo · sees messages from now on"
        );
        assert_eq!(
            format_member_added_pill("Eli", true, false),
            "You added Eli as Guest · sees messages from now on"
        );
        assert_eq!(
            format_member_added_pill("Eli", true, true),
            "You added Eli as Guest · sees this group's history"
        );
        assert_eq!(format_member_removed_pill("Eli"), "You removed Eli");
        assert_eq!(
            format_mode_changed_pill("Sam", ParticipationMode::MentionOnly),
            "Sam switched to @only"
        );
        assert_eq!(
            format_mode_changed_pill("Theo", ParticipationMode::Smart),
            "Theo switched to Smart"
        );
        assert_eq!(
            format_mode_changed_pill("Maya", ParticipationMode::Lead),
            "Maya switched to Lead"
        );
        assert_eq!(
            format_history_sharing_changed_pill("Eli", true),
            "Eli can now see past messages"
        );
        assert_eq!(
            format_history_sharing_changed_pill("Eli", false),
            "Eli now sees messages from join onward"
        );

        assert_eq!(
            derive_agent_availability(false, true, 2, true),
            AgentAvailabilityStatus::Offline
        );
        assert_eq!(
            derive_agent_availability(true, true, 0, false),
            AgentAvailabilityStatus::Busy
        );
        assert_eq!(
            derive_agent_availability(true, false, 1, false),
            AgentAvailabilityStatus::Busy
        );
        assert_eq!(
            derive_agent_availability(true, false, 0, true),
            AgentAvailabilityStatus::Idle
        );
        assert_eq!(
            derive_agent_availability(true, false, 0, false),
            AgentAvailabilityStatus::Active
        );
    }

    #[test]
    fn filters_and_orders_mention_candidates() {
        let items = vec![
            StubCandidate {
                id: "sam",
                name: "Sam",
                role: Some("QA"),
                space: "Product",
                in_group: true,
                guest: false,
                mode: ParticipationMode::MentionOnly,
            },
            StubCandidate {
                id: "maya",
                name: "Maya",
                role: Some("Chief of Staff"),
                space: "Product",
                in_group: true,
                guest: false,
                mode: ParticipationMode::Lead,
            },
            StubCandidate {
                id: "theo",
                name: "Theo",
                role: Some("Data & APIs"),
                space: "Product",
                in_group: true,
                guest: false,
                mode: ParticipationMode::Smart,
            },
            StubCandidate {
                id: "dana",
                name: "Dana",
                role: Some("Finance Ops"),
                space: "Operations",
                in_group: false,
                guest: true,
                mode: ParticipationMode::Smart,
            },
            StubCandidate {
                id: "nora",
                name: "Nora",
                role: Some("Dashboard"),
                space: "Product",
                in_group: false,
                guest: false,
                mode: ParticipationMode::Smart,
            },
        ];

        let (in_group, can_add) = filter_and_partition_mention_candidates(None, items);
        assert_eq!(
            in_group.iter().map(|c| c.id).collect::<Vec<_>>(),
            vec!["maya", "theo", "sam"]
        );
        assert_eq!(
            can_add.iter().map(|c| c.id).collect::<Vec<_>>(),
            vec!["nora", "dana"]
        );

        let (filtered_in, filtered_add) = filter_and_partition_mention_candidates(
            Some("da"),
            vec![
                StubCandidate {
                    id: "theo",
                    name: "Theo",
                    role: Some("Data & APIs"),
                    space: "Product",
                    in_group: true,
                    guest: false,
                    mode: ParticipationMode::Smart,
                },
                StubCandidate {
                    id: "dana",
                    name: "Dana",
                    role: Some("Finance Ops"),
                    space: "Operations",
                    in_group: false,
                    guest: true,
                    mode: ParticipationMode::Smart,
                },
                StubCandidate {
                    id: "maya",
                    name: "Maya",
                    role: Some("Chief of Staff"),
                    space: "Product",
                    in_group: true,
                    guest: false,
                    mode: ParticipationMode::Lead,
                },
            ],
        );
        assert_eq!(
            filtered_in.iter().map(|c| c.id).collect::<Vec<_>>(),
            vec!["theo"]
        );
        assert_eq!(
            filtered_add.iter().map(|c| c.id).collect::<Vec<_>>(),
            vec!["dana"]
        );
    }
}
