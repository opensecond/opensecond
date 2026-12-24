//! Pure zero-I/O domain rules for Group Info, cross-Space Guest classification (delegating to
//! [`crate::room_post::resolve_mention_target`] and [`crate::scope::check_agent_roster_membership`]),
//! per-member history visibility cutoffs, guest recall confinement, Agent Info owner authorization,
//! centered system event pill wording, live Agent availability, and `@mention` candidate
//! grouping/filtering.

use jiff::Timestamp;

use crate::agents::{Agent, AgentId};
use crate::ids::{MessageId, RoomId};
use crate::memory::recall::Filter;
use crate::message::Message;
use crate::rebac::SpaceAccess;
use crate::room_post::{
    MAX_MENTION_HOPS, MentionResolution, MentionResolutionInput, resolve_mention_target,
};
use crate::scope::{AgentMode, ScopeLifetime, ScopeMeta, ScopeRole, check_agent_roster_membership};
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

/// Outcome of classifying an agent for a group's `@mention` candidates or join eligibility,
/// delegating membership and Space checks directly to [`resolve_mention_target`] and
/// [`check_agent_roster_membership`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupCandidateMembership {
    /// Agent is disabled or ineligible.
    Ineligible,
    /// Agent is already participating in the group (`in_group`).
    InGroup {
        /// Whether its existing roster role is a Guest role.
        is_guest: bool,
    },
    /// Agent is not yet in the group and may be added (`can_add`).
    CanAdd {
        /// Whether adding this agent joins it as an isolated cross-Space Guest.
        is_cross_space_guest: bool,
    },
}

/// Classifies `agent` relative to group `meta` (in Space of `space_kind`) using the single
/// canonical mention/membership policy in [`resolve_mention_target`] and
/// [`check_agent_roster_membership`].
#[must_use]
pub fn classify_group_candidate(
    access: &SpaceAccess,
    agent: &Agent,
    meta: &ScopeMeta,
    space_kind: SpaceKind,
    existing_role: Option<ScopeRole>,
) -> GroupCandidateMembership {
    let resolution = resolve_mention_target(&MentionResolutionInput {
        mentioned_agent_id: agent.id.clone(),
        mentioned_home_space: agent.home_space,
        mentioned_principal_kind: agent.principal_kind,
        mentioned_enabled: agent.enabled,
        room_space: meta.space,
        room_lifetime: meta.lifetime,
        is_already_member: existing_role == Some(ScopeRole::Member),
        is_already_guest: existing_role.is_some_and(ScopeRole::is_guest),
        current_hop: 0,
        max_hops: MAX_MENTION_HOPS,
    });
    match resolution {
        MentionResolution::IgnoreDisabled | MentionResolution::BlockedHopLimit { .. } => {
            GroupCandidateMembership::Ineligible
        }
        MentionResolution::WakeInRoom => GroupCandidateMembership::InGroup {
            is_guest: existing_role.is_some_and(ScopeRole::is_guest),
        },
        MentionResolution::WakeSameSpaceMember => GroupCandidateMembership::CanAdd {
            is_cross_space_guest: false,
        },
        MentionResolution::OfferBoundedGuestInvite
        | MentionResolution::CrossSpaceRequiresBoundedThread => {
            let can_join_as_member =
                check_agent_roster_membership(access, agent, meta, space_kind, ScopeRole::Member)
                    .is_ok();
            GroupCandidateMembership::CanAdd {
                is_cross_space_guest: !can_join_as_member,
            }
        }
    }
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

/// Default canonical [`AgentMode`] for agents joining a group channel (`Listen` = Smart).
#[must_use]
pub const fn default_group_member_mode() -> AgentMode {
    AgentMode::Listen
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

/// Forces a recall [`Filter`] into strict cross-Space Guest confinement:
/// ONLY post-cutoff `chat` messages in `assigned_room` and the guest's own `agent-<id>` facts
/// may ever match — NEVER host-Space facts, shared owner facts, sibling channels, host
/// tasks/notes/sessions/voice, or pre-join messages.
///
/// Note: `exclude_sensitive_facts` stays `false` because `is_external_readable_fact` rejects
/// `agent-<id>` categories; `allowed_fact_category` already strictly rejects every owner,
/// sensitive, `health`, `money`, and host-Space fact category.
#[must_use]
pub fn constrain_recall_filter_for_guest(
    requested: &Filter,
    assigned_room: RoomId,
    agent_id: &AgentId,
    share_past_messages: bool,
    history_cutoff_message_id: Option<MessageId>,
) -> Filter {
    let source = match requested.source.as_deref() {
        None => None,
        Some("chat") => Some("chat".to_owned()),
        Some("fact") => Some("fact".to_owned()),
        Some(_) => Some("__guest_denied__".to_owned()),
    };
    Filter {
        source,
        since: requested.since,
        until: requested.until,
        without_notes: true,
        room: Some(assigned_room),
        space: None,
        exclude_sensitive_facts: false,
        after_chat_message_id: effective_history_cutoff(
            share_past_messages,
            history_cutoff_message_id,
        ),
        allowed_fact_category: Some(agent_id.facts_category()),
    }
}

/// Caller authority level for mutating sensitive Agent Info controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentInfoActor {
    /// Verified human owner device session.
    Owner,
    /// Non-owner caller (delegated user, agent token, or unverified actor).
    NonOwner,
}

/// Enforces owner-only authorization on mutating `monthly_limit`, `model_compute`, or `spend_cap`.
///
/// # Errors
///
/// Static `(code, message)` refusal when a non-owner attempts to mutate spend/compute controls.
pub const fn check_agent_info_spend_compute_auth(
    actor: AgentInfoActor,
    mutates_monthly_limit: bool,
    mutates_model_compute: bool,
    mutates_spend_cap: bool,
) -> Result<(), (&'static str, &'static str)> {
    if !matches!(actor, AgentInfoActor::Owner)
        && (mutates_monthly_limit || mutates_model_compute || mutates_spend_cap)
    {
        return Err((
            "owner_authorization_required",
            "Only the human owner may modify monthly spending limits, spend caps, or model/compute routing.",
        ));
    }
    Ok(())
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

/// Centered system event pill text when a member's canonical [`AgentMode`] changes.
#[must_use]
pub fn format_mode_changed_pill(agent_name: &str, mode: AgentMode) -> String {
    format!("{agent_name} switched to {}", mode.display_label())
}

/// Centered system event pill text when a group's Lead flag changes.
#[must_use]
pub fn format_lead_changed_pill(agent_name: &str, is_lead: bool) -> String {
    if is_lead {
        format!("{agent_name} is now group Lead")
    } else {
        format!("{agent_name} is no longer group Lead")
    }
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
    /// Canonical turn-taking mode (used for ordering `in_group` members).
    fn mode(&self) -> AgentMode;
    /// Whether this candidate is the designated group Lead (`in_group` ordering).
    fn is_lead(&self) -> bool;
}

const fn mode_sort_rank(mode: AgentMode) -> u8 {
    match mode {
        AgentMode::Active => 0,
        AgentMode::Listen => 1,
        AgentMode::Mention => 2,
    }
}

/// Filters `@mention` candidates by optional case-insensitive substring `query` and partitions
/// them into `(in_group, can_add)`.
///
/// `in_group` orders Lead first, then `Active -> Smart -> @only -> display_name`.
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
        b.is_lead()
            .cmp(&a.is_lead())
            .then_with(|| mode_sort_rank(a.mode()).cmp(&mode_sort_rank(b.mode())))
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
    use crate::agents::PrincipalKind;
    use crate::ids::SpaceId;
    use crate::message::Author;
    use crate::scope::Visibility;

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

    fn scope_meta(room: i64, space: i64, lifetime: ScopeLifetime) -> ScopeMeta {
        ScopeMeta {
            room: RoomId::new(room),
            space: SpaceId::new(space),
            visibility: Visibility::Private,
            lifetime,
            parent: Some(RoomId::MAIN),
            task: None,
            group_brief: None,
            lead_agent_id: None,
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
        mode: AgentMode,
        is_lead: bool,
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
        fn mode(&self) -> AgentMode {
            self.mode
        }
        fn is_lead(&self) -> bool {
            self.is_lead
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
    fn classifies_group_candidates_via_room_post_and_rebac() {
        let main = Agent::main();
        let theo = test_agent("theo", 2, PrincipalKind::InternalSpecialist);
        let eli = test_agent("eli", 1, PrincipalKind::InternalSpecialist);
        let ext = test_agent("liaison", 3, PrincipalKind::ExternalPrincipal);
        let mut disabled = test_agent("off", 2, PrincipalKind::InternalSpecialist);
        disabled.enabled = false;

        let mut access = SpaceAccess::new().unwrap();
        for a in [&main, &theo, &eli, &ext, &disabled] {
            access
                .bind_agent_space(&a.id, a.home_space, a.principal_kind)
                .unwrap();
        }
        let shared_meta = scope_meta(20, 2, ScopeLifetime::Ongoing);
        let agent_space_meta = scope_meta(40, 4, ScopeLifetime::Ongoing);

        assert_eq!(
            classify_group_candidate(&access, &disabled, &shared_meta, SpaceKind::Shared, None),
            GroupCandidateMembership::Ineligible
        );
        assert_eq!(
            classify_group_candidate(
                &access,
                &theo,
                &shared_meta,
                SpaceKind::Shared,
                Some(ScopeRole::Member)
            ),
            GroupCandidateMembership::InGroup { is_guest: false }
        );
        assert_eq!(
            classify_group_candidate(
                &access,
                &eli,
                &shared_meta,
                SpaceKind::Shared,
                Some(ScopeRole::ChannelGuest)
            ),
            GroupCandidateMembership::InGroup { is_guest: true }
        );
        assert_eq!(
            classify_group_candidate(&access, &theo, &shared_meta, SpaceKind::Shared, None),
            GroupCandidateMembership::CanAdd {
                is_cross_space_guest: false
            }
        );
        assert_eq!(
            classify_group_candidate(&access, &main, &shared_meta, SpaceKind::Shared, None),
            GroupCandidateMembership::CanAdd {
                is_cross_space_guest: false
            }
        );
        assert_eq!(
            classify_group_candidate(&access, &main, &agent_space_meta, SpaceKind::Agent, None),
            GroupCandidateMembership::CanAdd {
                is_cross_space_guest: true
            }
        );
        assert_eq!(
            classify_group_candidate(&access, &eli, &shared_meta, SpaceKind::Shared, None),
            GroupCandidateMembership::CanAdd {
                is_cross_space_guest: true
            }
        );
        assert_eq!(
            classify_group_candidate(&access, &ext, &shared_meta, SpaceKind::Shared, None),
            GroupCandidateMembership::CanAdd {
                is_cross_space_guest: true
            }
        );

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
        assert_eq!(default_group_member_mode(), AgentMode::Listen);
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
    fn constrains_guest_recall_filter_against_escapes() {
        let eli = AgentId::parse("eli").unwrap();
        let attempt = Filter {
            source: Some("note".to_owned()),
            since: None,
            until: None,
            without_notes: false,
            room: Some(RoomId::new(99)),
            space: Some(SpaceId::new(2)),
            exclude_sensitive_facts: false,
            after_chat_message_id: None,
            allowed_fact_category: None,
        };
        let locked = constrain_recall_filter_for_guest(
            &attempt,
            RoomId::new(20),
            &eli,
            false,
            Some(MessageId::new(10)),
        );
        assert_eq!(locked.source.as_deref(), Some("__guest_denied__"));
        assert_eq!(locked.room, Some(RoomId::new(20)));
        assert_eq!(locked.space, None);
        assert!(locked.without_notes);
        assert!(!locked.exclude_sensitive_facts);
        assert_eq!(locked.after_chat_message_id, Some(MessageId::new(10)));
        assert_eq!(locked.allowed_fact_category.as_deref(), Some("agent-eli"));

        let broad = Filter {
            source: None,
            room: Some(RoomId::new(99)),
            space: Some(SpaceId::new(2)),
            ..Filter::default()
        };
        let locked_broad = constrain_recall_filter_for_guest(
            &broad,
            RoomId::new(20),
            &eli,
            true,
            Some(MessageId::new(10)),
        );
        assert_eq!(locked_broad.source, None);
        assert_eq!(locked_broad.after_chat_message_id, None);
        assert_eq!(locked_broad.room, Some(RoomId::new(20)));
        assert_eq!(locked_broad.space, None);
        assert_eq!(
            locked_broad.allowed_fact_category.as_deref(),
            Some("agent-eli")
        );
    }

    #[test]
    fn enforces_owner_only_spend_and_compute_authorization() {
        assert_eq!(
            check_agent_info_spend_compute_auth(AgentInfoActor::Owner, true, true, true),
            Ok(())
        );
        assert_eq!(
            check_agent_info_spend_compute_auth(AgentInfoActor::NonOwner, false, false, false),
            Ok(())
        );
        for (ml, mc, sc) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let err = check_agent_info_spend_compute_auth(AgentInfoActor::NonOwner, ml, mc, sc)
                .unwrap_err();
            assert_eq!(err.0, "owner_authorization_required");
        }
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
            format_mode_changed_pill("Sam", AgentMode::Mention),
            "Sam switched to @only"
        );
        assert_eq!(
            format_mode_changed_pill("Theo", AgentMode::Listen),
            "Theo switched to Smart"
        );
        assert_eq!(
            format_mode_changed_pill("Maya", AgentMode::Active),
            "Maya switched to Active"
        );
        assert_eq!(
            format_lead_changed_pill("Maya", true),
            "Maya is now group Lead"
        );
        assert_eq!(
            format_lead_changed_pill("Maya", false),
            "Maya is no longer group Lead"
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

    #[expect(
        clippy::too_many_arguments,
        reason = "compact test fixture builder for StubCandidate"
    )]
    const fn stub(
        id: &'static str,
        name: &'static str,
        role: Option<&'static str>,
        space: &'static str,
        in_group: bool,
        guest: bool,
        mode: AgentMode,
        is_lead: bool,
    ) -> StubCandidate {
        StubCandidate {
            id,
            name,
            role,
            space,
            in_group,
            guest,
            mode,
            is_lead,
        }
    }

    #[test]
    fn orders_mention_candidates_lead_first_then_mode() {
        let items = vec![
            stub(
                "sam",
                "Sam",
                Some("QA"),
                "Product",
                true,
                false,
                AgentMode::Mention,
                false,
            ),
            stub(
                "maya",
                "Maya",
                Some("Chief of Staff"),
                "Product",
                true,
                false,
                AgentMode::Listen,
                true,
            ),
            stub(
                "theo",
                "Theo",
                Some("Data & APIs"),
                "Product",
                true,
                false,
                AgentMode::Active,
                false,
            ),
            stub(
                "dana",
                "Dana",
                Some("Finance Ops"),
                "Operations",
                false,
                true,
                AgentMode::Listen,
                false,
            ),
            stub(
                "nora",
                "Nora",
                Some("Dashboard"),
                "Product",
                false,
                false,
                AgentMode::Listen,
                false,
            ),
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
    }

    #[test]
    fn filters_mention_candidates_by_substring() {
        let (filtered_in, filtered_add) = filter_and_partition_mention_candidates(
            Some("da"),
            vec![
                stub(
                    "theo",
                    "Theo",
                    Some("Data & APIs"),
                    "Product",
                    true,
                    false,
                    AgentMode::Listen,
                    false,
                ),
                stub(
                    "dana",
                    "Dana",
                    Some("Finance Ops"),
                    "Operations",
                    false,
                    true,
                    AgentMode::Listen,
                    false,
                ),
                stub(
                    "maya",
                    "Maya",
                    Some("Chief of Staff"),
                    "Product",
                    true,
                    false,
                    AgentMode::Active,
                    true,
                ),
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
