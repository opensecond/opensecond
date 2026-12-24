//! Pure zero-I/O rules for member-scoped room posting, `@mention` Space resolution, anti-loop
//! hop/rate limits, and quiet delegation handoff formatting.

use jiff::{SignedDuration, Timestamp};

use crate::agents::{AgentId, AgentPrincipalKind};
use crate::ids::{RoomId, SpaceId};
use crate::scope::{ScopeLifetime, ScopeRole};

/// Maximum `@mention` reply hop depth before mention fan-out stops to prevent agent loops.
pub const MAX_MENTION_HOPS: u32 = 3;

/// Maximum unprompted posts a configured agent may emit per rolling hour.
pub const MAX_UNPROMPTED_POSTS_PER_HOUR: u32 = 6;

/// Rolling window used for [`check_unprompted_post_rate`].
pub const UNPROMPTED_POST_WINDOW: SignedDuration = SignedDuration::from_hours(1);

/// Inputs for Rule 1: deciding whether an agent may post directly into a target room.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each boolean captures an independent security/access predicate"
)]
pub struct RoomPostAccessInput {
    /// Agent attempting to post.
    pub actor_agent_id: AgentId,
    /// Home Space of the acting agent.
    pub actor_home_space: SpaceId,
    /// Principal kind of the acting agent.
    pub actor_principal_kind: AgentPrincipalKind,
    /// Whether the acting agent is enabled.
    pub actor_enabled: bool,
    /// Target room id.
    pub target_room_id: RoomId,
    /// Space owning the target room.
    pub target_room_space: SpaceId,
    /// Lifetime of the target room (`Ongoing`, `Direct`, or `Bounded`).
    pub target_room_lifetime: ScopeLifetime,
    /// Whether the target room belongs to a family member.
    pub target_is_family_room: bool,
    /// Whether the post goes through an external bridge (Slack, WhatsApp, email, etc.).
    pub target_is_external_bridge: bool,
    /// Whether the post would be sent in the owner's name.
    pub send_as_owner: bool,
    /// Explicit `scope_agents` membership role of the acting agent on `target_room_id`, if any.
    pub membership: Option<ScopeRole>,
}

/// Outcome of [`evaluate_room_post_access`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomPostDecision {
    /// Allowed to post directly without owner approval.
    AllowDirect,
    /// Must go through approval / guard before sending.
    RequireApproval {
        /// Human-readable reason approval is required.
        reason: String,
    },
    /// Strictly refused.
    Deny {
        /// Stable machine-readable error code.
        code: &'static str,
        /// Human-readable reason for refusal.
        reason: String,
    },
}

/// Rule 1: Evaluates whether an agent may post into a target room directly, needs approval, or is
/// strictly denied.
///
/// - Disabled or legacy-orphaned agents are always denied.
/// - External bridges (Slack/WhatsApp/email) and posts sent in the owner's name always require
///   approval/guard.
/// - Non-main agents cannot post into family rooms.
/// - `main` may post directly into non-external rooms.
/// - A configured agent with an explicit `ThreadGuest` grant may post directly only in bounded
///   threads.
/// - A configured agent with an explicit `Member` grant may post directly when the room is in
///   its home Space (and external principals are barred from the Personal Space); cross-Space
///   member posts require approval.
/// - Non-members are strictly denied (external principals get `external_principal_forbidden`).
#[must_use]
pub fn evaluate_room_post_access(input: &RoomPostAccessInput) -> RoomPostDecision {
    if !input.actor_enabled || input.actor_agent_id.is_legacy_orphaned() {
        return RoomPostDecision::Deny {
            code: "agent_disabled",
            reason: format!("Agent '{}' is disabled.", input.actor_agent_id),
        };
    }
    if input.target_is_external_bridge || input.send_as_owner {
        let reason = if input.send_as_owner {
            "Posting in the owner's name requires explicit approval.".to_owned()
        } else {
            "Posting to an external bridge requires explicit approval.".to_owned()
        };
        return RoomPostDecision::RequireApproval { reason };
    }
    if input.target_is_family_room && !input.actor_agent_id.is_main() {
        return RoomPostDecision::Deny {
            code: "family_room_forbidden",
            reason: "Configured agents may not post into family rooms.".to_owned(),
        };
    }
    if input.actor_agent_id.is_main() {
        return RoomPostDecision::AllowDirect;
    }
    match input.membership {
        Some(ScopeRole::ThreadGuest) => {
            if input.target_room_lifetime == ScopeLifetime::Bounded {
                RoomPostDecision::AllowDirect
            } else {
                RoomPostDecision::Deny {
                    code: "guest_bounded_only",
                    reason: "Guest grants only permit posting in bounded threads.".to_owned(),
                }
            }
        }
        Some(ScopeRole::ChannelGuest) => {
            if input.target_room_lifetime == ScopeLifetime::Ongoing {
                RoomPostDecision::AllowDirect
            } else {
                RoomPostDecision::Deny {
                    code: "guest_channel_only",
                    reason: "Channel guest grants only permit posting in the assigned channel."
                        .to_owned(),
                }
            }
        }
        Some(ScopeRole::Member) => {
            if input.actor_principal_kind == AgentPrincipalKind::ExternalPrincipal
                && input.target_room_space == SpaceId::PERSONAL
            {
                return RoomPostDecision::Deny {
                    code: "external_principal_forbidden",
                    reason: "External-principal agents may not post into Personal Space rooms."
                        .to_owned(),
                };
            }
            if input.actor_home_space == input.target_room_space {
                RoomPostDecision::AllowDirect
            } else {
                RoomPostDecision::RequireApproval {
                    reason: "Target room belongs to another Space; approval is required."
                        .to_owned(),
                }
            }
        }
        None => {
            if input.actor_principal_kind == AgentPrincipalKind::ExternalPrincipal {
                RoomPostDecision::Deny {
                    code: "external_principal_forbidden",
                    reason: "External-principal agents are not permitted in this room.".to_owned(),
                }
            } else {
                RoomPostDecision::Deny {
                    code: "not_room_member",
                    reason: format!(
                        "Agent '{}' is not a member or guest of room {}.",
                        input.actor_agent_id, input.target_room_id
                    ),
                }
            }
        }
    }
}

/// Inputs for Rule 2: resolving an `@mention` inside a room with Space and anti-loop rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionResolutionInput {
    /// Mentioned agent id.
    pub mentioned_agent_id: AgentId,
    /// Home Space of the mentioned agent.
    pub mentioned_home_space: SpaceId,
    /// Principal kind of the mentioned agent.
    pub mentioned_principal_kind: AgentPrincipalKind,
    /// Whether the mentioned agent is enabled.
    pub mentioned_enabled: bool,
    /// Space owning the room where the mention appeared.
    pub room_space: SpaceId,
    /// Lifetime of the room where the mention appeared.
    pub room_lifetime: ScopeLifetime,
    /// Whether the mentioned agent is already an explicit member of the room.
    pub is_already_member: bool,
    /// Whether the mentioned agent already holds a guest grant on the room.
    pub is_already_guest: bool,
    /// Hop depth carried by the message containing the mention.
    pub current_hop: u32,
    /// Maximum allowed hop depth (defaults to [`MAX_MENTION_HOPS`]).
    pub max_hops: u32,
}

/// Outcome of [`resolve_mention_target`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MentionResolution {
    /// Mentioned agent is disabled; do nothing.
    IgnoreDisabled,
    /// Hop cap reached; refuse to wake to prevent agent-to-agent loops.
    BlockedHopLimit {
        /// Hop depth of the incoming message.
        current_hop: u32,
        /// Configured cap.
        max_hops: u32,
    },
    /// Already a member or guest of the room; wake directly.
    WakeInRoom,
    /// Belongs to the room's own Space (and principal rules allow it); wake as same-Space member.
    WakeSameSpaceMember,
    /// Genuinely cross-Space (or external targeting Personal) inside a bounded thread: offer a
    /// bounded guest-thread invite rather than waking silently.
    OfferBoundedGuestInvite,
    /// Genuinely cross-Space (or external targeting Personal) inside an ongoing/direct room:
    /// requires creating or using a bounded thread for a guest invite.
    CrossSpaceRequiresBoundedThread,
}

/// Rule 2: Resolves an `@Agent` mention inside a room, honoring Space boundaries and anti-loop
/// hop limits.
#[must_use]
pub fn resolve_mention_target(input: &MentionResolutionInput) -> MentionResolution {
    if !input.mentioned_enabled {
        return MentionResolution::IgnoreDisabled;
    }
    if input.current_hop >= input.max_hops {
        return MentionResolution::BlockedHopLimit {
            current_hop: input.current_hop,
            max_hops: input.max_hops,
        };
    }
    if input.is_already_member || input.is_already_guest {
        return MentionResolution::WakeInRoom;
    }
    let blocked_external_personal = input.mentioned_principal_kind
        == AgentPrincipalKind::ExternalPrincipal
        && input.room_space == SpaceId::PERSONAL;
    if input.mentioned_home_space == input.room_space && !blocked_external_personal {
        return MentionResolution::WakeSameSpaceMember;
    }
    if input.room_lifetime == ScopeLifetime::Bounded {
        MentionResolution::OfferBoundedGuestInvite
    } else {
        MentionResolution::CrossSpaceRequiresBoundedThread
    }
}

/// Outcome of [`check_unprompted_post_rate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateLimitDecision {
    /// Post is within the rolling window cap.
    Allowed {
        /// Remaining posts allowed in the current window after this post.
        remaining: u32,
    },
    /// Post cap reached for the current window.
    Exceeded {
        /// Number of recent posts already inside the window.
        count: u32,
        /// Maximum allowed posts inside the window.
        cap: u32,
        /// Seconds until the oldest post in the window expires.
        retry_after_secs: i64,
    },
}

/// Anti-loop rate limiter for unprompted agent posts inside a rolling `window`.
#[must_use]
pub fn check_unprompted_post_rate(
    recent_timestamps: &[Timestamp],
    now: Timestamp,
    window: SignedDuration,
    cap: u32,
) -> RateLimitDecision {
    if cap == 0 {
        return RateLimitDecision::Exceeded {
            count: u32::try_from(recent_timestamps.len()).unwrap_or(u32::MAX),
            cap,
            retry_after_secs: window.as_secs().max(0),
        };
    }
    let mut in_window: Vec<Timestamp> = recent_timestamps
        .iter()
        .copied()
        .filter(|&at| at <= now && now.duration_since(at) < window)
        .collect();
    in_window.sort();
    let count = u32::try_from(in_window.len()).unwrap_or(u32::MAX);
    if count >= cap {
        let oldest = in_window[0];
        let elapsed = now.duration_since(oldest);
        let remaining_dur = window.checked_sub(elapsed).unwrap_or(SignedDuration::ZERO);
        let retry_after_secs = remaining_dur.as_secs().max(1);
        return RateLimitDecision::Exceeded {
            count,
            cap,
            retry_after_secs,
        };
    }
    RateLimitDecision::Allowed {
        remaining: cap - count - 1,
    }
}

/// Rule 3: Formats the single quiet parent-room handoff line posted when delegating work:
/// `"<From> → <To>: <title> · thread-<id>"`.
#[must_use]
pub fn format_delegation_handoff_line(
    from_name: &str,
    to_name: &str,
    title: &str,
    child_room_id: RoomId,
) -> String {
    let from = normalize_one_line(from_name, "Agent");
    let to = normalize_one_line(to_name, "Agent");
    let clean_title = normalize_one_line(title, "Delegated task");
    format!("{from} \u{2192} {to}: {clean_title} \u{b7} thread-{child_room_id}")
}

fn normalize_one_line(raw: &str, fallback: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        fallback.to_owned()
    } else {
        collapsed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: &str) -> AgentId {
        AgentId::parse(id).expect("valid agent id")
    }

    fn ts(offset_secs: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + offset_secs).expect("valid timestamp")
    }

    fn base_access() -> RoomPostAccessInput {
        RoomPostAccessInput {
            actor_agent_id: agent("reviewer"),
            actor_home_space: SpaceId::PERSONAL,
            actor_principal_kind: AgentPrincipalKind::InternalSpecialist,
            actor_enabled: true,
            target_room_id: RoomId::new(10),
            target_room_space: SpaceId::PERSONAL,
            target_room_lifetime: ScopeLifetime::Ongoing,
            target_is_family_room: false,
            target_is_external_bridge: false,
            send_as_owner: false,
            membership: Some(ScopeRole::Member),
        }
    }

    #[test]
    fn room_post_access_allows_member_same_space_and_bounded_guest() {
        assert_eq!(
            evaluate_room_post_access(&base_access()),
            RoomPostDecision::AllowDirect
        );
        let guest_bounded = RoomPostAccessInput {
            actor_home_space: SpaceId::new(2),
            membership: Some(ScopeRole::ThreadGuest),
            target_room_lifetime: ScopeLifetime::Bounded,
            ..base_access()
        };
        assert_eq!(
            evaluate_room_post_access(&guest_bounded),
            RoomPostDecision::AllowDirect
        );
        let guest_ongoing = RoomPostAccessInput {
            target_room_lifetime: ScopeLifetime::Ongoing,
            ..guest_bounded
        };
        assert!(matches!(
            evaluate_room_post_access(&guest_ongoing),
            RoomPostDecision::Deny {
                code: "guest_bounded_only",
                ..
            }
        ));
    }

    #[test]
    fn room_post_access_blocks_non_member_external_disabled_and_family() {
        let non_member = RoomPostAccessInput {
            membership: None,
            ..base_access()
        };
        assert!(matches!(
            evaluate_room_post_access(&non_member),
            RoomPostDecision::Deny {
                code: "not_room_member",
                ..
            }
        ));
        let external_non_member = RoomPostAccessInput {
            actor_principal_kind: AgentPrincipalKind::ExternalPrincipal,
            membership: None,
            ..base_access()
        };
        assert!(matches!(
            evaluate_room_post_access(&external_non_member),
            RoomPostDecision::Deny {
                code: "external_principal_forbidden",
                ..
            }
        ));
        let external_personal_member = RoomPostAccessInput {
            actor_principal_kind: AgentPrincipalKind::ExternalPrincipal,
            membership: Some(ScopeRole::Member),
            ..base_access()
        };
        assert!(matches!(
            evaluate_room_post_access(&external_personal_member),
            RoomPostDecision::Deny {
                code: "external_principal_forbidden",
                ..
            }
        ));
        let disabled = RoomPostAccessInput {
            actor_enabled: false,
            ..base_access()
        };
        assert!(matches!(
            evaluate_room_post_access(&disabled),
            RoomPostDecision::Deny {
                code: "agent_disabled",
                ..
            }
        ));
        let orphaned = RoomPostAccessInput {
            actor_agent_id: AgentId::LEGACY_ORPHANED,
            ..base_access()
        };
        assert!(matches!(
            evaluate_room_post_access(&orphaned),
            RoomPostDecision::Deny {
                code: "agent_disabled",
                ..
            }
        ));
        let family = RoomPostAccessInput {
            target_is_family_room: true,
            ..base_access()
        };
        assert!(matches!(
            evaluate_room_post_access(&family),
            RoomPostDecision::Deny {
                code: "family_room_forbidden",
                ..
            }
        ));
    }

    #[test]
    fn room_post_access_requires_approval_for_cross_space_external_bridge_or_owner_voice() {
        let cross_space = RoomPostAccessInput {
            target_room_space: SpaceId::new(2),
            ..base_access()
        };
        assert!(matches!(
            evaluate_room_post_access(&cross_space),
            RoomPostDecision::RequireApproval { .. }
        ));
        let bridge = RoomPostAccessInput {
            actor_agent_id: AgentId::MAIN,
            target_is_external_bridge: true,
            ..base_access()
        };
        assert!(matches!(
            evaluate_room_post_access(&bridge),
            RoomPostDecision::RequireApproval { .. }
        ));
        let as_owner = RoomPostAccessInput {
            actor_agent_id: AgentId::MAIN,
            send_as_owner: true,
            ..base_access()
        };
        assert!(matches!(
            evaluate_room_post_access(&as_owner),
            RoomPostDecision::RequireApproval { .. }
        ));
        let main_direct = RoomPostAccessInput {
            actor_agent_id: AgentId::MAIN,
            membership: None,
            target_room_space: SpaceId::new(3),
            ..base_access()
        };
        assert_eq!(
            evaluate_room_post_access(&main_direct),
            RoomPostDecision::AllowDirect
        );
    }

    #[test]
    fn mention_resolution_handles_same_space_cross_space_and_hop_cap() {
        let base = MentionResolutionInput {
            mentioned_agent_id: AgentId::MAIN,
            mentioned_home_space: SpaceId::PERSONAL,
            mentioned_principal_kind: AgentPrincipalKind::InternalSpecialist,
            mentioned_enabled: true,
            room_space: SpaceId::PERSONAL,
            room_lifetime: ScopeLifetime::Direct,
            is_already_member: false,
            is_already_guest: false,
            current_hop: 0,
            max_hops: MAX_MENTION_HOPS,
        };
        assert_eq!(
            resolve_mention_target(&base),
            MentionResolution::WakeSameSpaceMember
        );
        assert_eq!(
            resolve_mention_target(&MentionResolutionInput {
                is_already_member: true,
                ..base.clone()
            }),
            MentionResolution::WakeInRoom
        );
        assert_eq!(
            resolve_mention_target(&MentionResolutionInput {
                current_hop: MAX_MENTION_HOPS,
                ..base.clone()
            }),
            MentionResolution::BlockedHopLimit {
                current_hop: MAX_MENTION_HOPS,
                max_hops: MAX_MENTION_HOPS,
            }
        );
        assert_eq!(
            resolve_mention_target(&MentionResolutionInput {
                mentioned_enabled: false,
                ..base.clone()
            }),
            MentionResolution::IgnoreDisabled
        );
        assert_eq!(
            resolve_mention_target(&MentionResolutionInput {
                mentioned_home_space: SpaceId::new(2),
                room_lifetime: ScopeLifetime::Bounded,
                ..base.clone()
            }),
            MentionResolution::OfferBoundedGuestInvite
        );
        assert_eq!(
            resolve_mention_target(&MentionResolutionInput {
                mentioned_home_space: SpaceId::new(2),
                room_lifetime: ScopeLifetime::Ongoing,
                ..base.clone()
            }),
            MentionResolution::CrossSpaceRequiresBoundedThread
        );
        assert_eq!(
            resolve_mention_target(&MentionResolutionInput {
                mentioned_principal_kind: AgentPrincipalKind::ExternalPrincipal,
                room_lifetime: ScopeLifetime::Bounded,
                ..base
            }),
            MentionResolution::OfferBoundedGuestInvite
        );
    }

    #[test]
    fn unprompted_post_rate_limit_enforces_rolling_window_cap() {
        let now = ts(4_000);
        // One older post outside the 1h window is ignored.
        let recent = vec![
            ts(100),
            ts(1_000),
            ts(1_500),
            ts(2_000),
            ts(2_500),
            ts(3_000),
        ];
        assert_eq!(
            check_unprompted_post_rate(
                &recent,
                now,
                UNPROMPTED_POST_WINDOW,
                MAX_UNPROMPTED_POSTS_PER_HOUR
            ),
            RateLimitDecision::Allowed { remaining: 0 }
        );
        let mut full = recent;
        full.push(ts(3_500));
        assert_eq!(
            check_unprompted_post_rate(
                &full,
                now,
                UNPROMPTED_POST_WINDOW,
                MAX_UNPROMPTED_POSTS_PER_HOUR
            ),
            RateLimitDecision::Exceeded {
                count: 6,
                cap: 6,
                retry_after_secs: 600,
            }
        );
    }

    #[test]
    fn handoff_line_formats_single_quiet_line() {
        let line = format_delegation_handoff_line(
            "Main",
            "  QA  Bot ",
            "Verify\nlogin flow",
            RoomId::new(42),
        );
        assert_eq!(
            line,
            "Main \u{2192} QA Bot: Verify login flow \u{b7} thread-42"
        );
    }
}
