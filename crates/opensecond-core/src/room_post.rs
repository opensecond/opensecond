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

/// Acting agent context evaluated by [`may_post`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostActor {
    /// Agent attempting to post.
    pub agent_id: AgentId,
    /// Home Space of the acting agent.
    pub space: SpaceId,
    /// Principal kind (`InternalSpecialist` or `ExternalPrincipal`).
    pub principal_kind: AgentPrincipalKind,
    /// Whether the acting agent is enabled.
    pub enabled: bool,
    /// Whether the caller is executing inside a guest session (`thread_guest` or
    /// `channel_guest`). Guests never get cross-room posting.
    pub is_guest_session: bool,
    /// Origin room of the caller's execution session, when known.
    pub origin_room_id: Option<RoomId>,
}

/// Target room context evaluated by [`may_post`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostRoom {
    /// Target room id.
    pub room_id: RoomId,
    /// Owning Space of the target room (`None` fails closed).
    pub space: Option<SpaceId>,
    /// Lifetime of the target room (`Ongoing`, `Direct`, or `Bounded`).
    pub lifetime: ScopeLifetime,
    /// Whether the target room belongs to a family member.
    pub is_family_room: bool,
    /// Whether the target is an external bridge (Slack, WhatsApp, email, etc.).
    pub is_external_bridge: bool,
    /// Whether the post would be sent in the owner's name.
    pub send_as_owner: bool,
    /// Effective membership or guest grant role of `actor` on `room_id`, if any.
    pub membership: Option<ScopeRole>,
}

/// Fail-closed refusal returned by [`may_post`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PostRefusal {
    /// Acting agent is disabled or legacy-orphaned.
    #[error("Agent '{agent}' is disabled.")]
    AgentDisabled {
        /// Disabled agent id.
        agent: AgentId,
    },
    /// Posting in the owner's name is never permitted through `agent_send`.
    #[error("Posting in the owner's name is refused here; use the approval path.")]
    OwnerVoiceRefused,
    /// Posting to an external bridge is never permitted through `agent_send`.
    #[error("Posting to an external bridge is refused here; use the approval path.")]
    ExternalBridgeRefused,
    /// Non-main agents cannot post into family rooms.
    #[error("Configured agents may not post into family rooms.")]
    FamilyRoomForbidden,
    /// Guest sessions cannot post outside their origin room.
    #[error("Guest sessions may not post outside their assigned room.")]
    GuestCrossRoomForbidden,
    /// Target room lacks a valid owning Space.
    #[error("Target room {room_id} has no valid owning Space.")]
    MissingRoomSpace {
        /// Room missing a Space assignment.
        room_id: RoomId,
    },
    /// Cross-Space posting is refused here and must use the approval path.
    #[error(
        "Target room belongs to another Space; cross-Space posting is refused here and requires the approval path."
    )]
    CrossSpaceForbidden {
        /// Acting agent's home Space.
        actor_space: SpaceId,
        /// Target room's Space.
        room_space: SpaceId,
    },
    /// External-principal agent attempted to post into the Personal Space or a non-member room.
    #[error("External-principal agents are not permitted to post in this room.")]
    ExternalPrincipalForbidden,
    /// A `ThreadGuest` grant applies only to bounded threads.
    #[error("Guest grants only permit posting in bounded threads.")]
    GuestBoundedOnly,
    /// A `ChannelGuest` grant applies only to its assigned ongoing channel.
    #[error("Channel guest grants only permit posting in the assigned channel.")]
    GuestChannelOnly,
    /// Acting agent is neither a member nor a guest of the target room.
    #[error("Agent '{agent}' is not a member or guest of room {room_id}.")]
    NotRoomMember {
        /// Acting agent id.
        agent: AgentId,
        /// Target room id.
        room_id: RoomId,
    },
}

impl PostRefusal {
    /// Stable machine-readable error code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::AgentDisabled { .. } => "agent_disabled",
            Self::OwnerVoiceRefused => "owner_voice_refused",
            Self::ExternalBridgeRefused => "external_bridge_refused",
            Self::FamilyRoomForbidden => "family_room_forbidden",
            Self::GuestCrossRoomForbidden => "guest_cross_room_forbidden",
            Self::MissingRoomSpace { .. } => "room_missing_space",
            Self::CrossSpaceForbidden { .. } => "cross_space_forbidden",
            Self::ExternalPrincipalForbidden => "external_principal_forbidden",
            Self::GuestBoundedOnly => "guest_bounded_only",
            Self::GuestChannelOnly => "guest_channel_only",
            Self::NotRoomMember { .. } => "not_room_member",
        }
    }
}

/// Evaluates whether `actor` may post directly into `room` without owner approval:
///
/// - `actor` is enabled and not legacy-orphaned;
/// - not in the owner's name and not targeting an external bridge;
/// - not a family room for non-`main` actors;
/// - guest sessions may never post outside their exact `origin_room_id`;
/// - `room.space` is present and positive (rooms without a Space fail closed);
/// - `actor` is a `Member` of `room` with `room.space == actor.space` (external principals are
///   still barred from [`SpaceId::PERSONAL`]), OR holds a guest grant on that exact room
///   (`ThreadGuest` on a `Bounded` room, or `ChannelGuest` on an `Ongoing` room).
///
/// # Errors
///
/// Returns the first failing [`PostRefusal`].
pub fn may_post(actor: &PostActor, room: &PostRoom) -> Result<(), PostRefusal> {
    if !actor.enabled || actor.agent_id.is_legacy_orphaned() {
        return Err(PostRefusal::AgentDisabled {
            agent: actor.agent_id.clone(),
        });
    }
    if room.send_as_owner {
        return Err(PostRefusal::OwnerVoiceRefused);
    }
    if room.is_external_bridge {
        return Err(PostRefusal::ExternalBridgeRefused);
    }
    if room.is_family_room && !actor.agent_id.is_main() {
        return Err(PostRefusal::FamilyRoomForbidden);
    }
    if actor.is_guest_session && actor.origin_room_id != Some(room.room_id) {
        return Err(PostRefusal::GuestCrossRoomForbidden);
    }
    let Some(target_space) = room.space.filter(|space| space.get() > 0) else {
        return Err(PostRefusal::MissingRoomSpace {
            room_id: room.room_id,
        });
    };
    match room.membership {
        Some(ScopeRole::Member) => {
            if actor.principal_kind == AgentPrincipalKind::ExternalPrincipal
                && target_space == SpaceId::PERSONAL
            {
                return Err(PostRefusal::ExternalPrincipalForbidden);
            }
            if target_space == actor.space {
                Ok(())
            } else {
                Err(PostRefusal::CrossSpaceForbidden {
                    actor_space: actor.space,
                    room_space: target_space,
                })
            }
        }
        Some(ScopeRole::ThreadGuest) => {
            if room.lifetime == ScopeLifetime::Bounded {
                Ok(())
            } else {
                Err(PostRefusal::GuestBoundedOnly)
            }
        }
        Some(ScopeRole::ChannelGuest) => {
            if room.lifetime == ScopeLifetime::Ongoing {
                Ok(())
            } else {
                Err(PostRefusal::GuestChannelOnly)
            }
        }
        None => {
            if actor.principal_kind == AgentPrincipalKind::ExternalPrincipal {
                Err(PostRefusal::ExternalPrincipalForbidden)
            } else {
                Err(PostRefusal::NotRoomMember {
                    agent: actor.agent_id.clone(),
                    room_id: room.room_id,
                })
            }
        }
    }
}

/// Returns `true` when `raw` looks like an external bridge destination (Slack, WhatsApp, email,
/// SMS, or chat-app bridge identifier) rather than an internal room.
#[must_use]
pub fn looks_like_external_bridge_target(raw: &str) -> bool {
    const PREFIXES: [&str; 9] = [
        "slack:",
        "whatsapp:",
        "wa:",
        "email:",
        "mailto:",
        "sms:",
        "imessage:",
        "telegram:",
        "discord:",
    ];
    const SUFFIXES: [&str; 3] = ["@s.whatsapp.net", "@g.us", "@lid"];
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    PREFIXES.iter().any(|prefix| lower.starts_with(prefix))
        || SUFFIXES.iter().any(|suffix| lower.ends_with(suffix))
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

    fn base_actor() -> PostActor {
        PostActor {
            agent_id: agent("designer"),
            space: SpaceId::PERSONAL,
            principal_kind: AgentPrincipalKind::InternalSpecialist,
            enabled: true,
            is_guest_session: false,
            origin_room_id: Some(RoomId::new(10)),
        }
    }

    fn base_room() -> PostRoom {
        PostRoom {
            room_id: RoomId::new(20),
            space: Some(SpaceId::PERSONAL),
            lifetime: ScopeLifetime::Ongoing,
            is_family_room: false,
            is_external_bridge: false,
            send_as_owner: false,
            membership: Some(ScopeRole::Member),
        }
    }

    #[test]
    fn may_post_allows_same_space_member_across_lifetimes_and_exact_guest_grants() {
        let actor = base_actor();
        for lifetime in [
            ScopeLifetime::Ongoing,
            ScopeLifetime::Direct,
            ScopeLifetime::Bounded,
        ] {
            let room = PostRoom {
                lifetime,
                ..base_room()
            };
            assert_eq!(may_post(&actor, &room), Ok(()), "lifetime={lifetime:?}");
        }

        // ThreadGuest allowed on bounded thread (same Space and cross Space).
        let thread_guest_same = PostRoom {
            lifetime: ScopeLifetime::Bounded,
            membership: Some(ScopeRole::ThreadGuest),
            ..base_room()
        };
        assert_eq!(may_post(&actor, &thread_guest_same), Ok(()));
        let thread_guest_cross = PostRoom {
            space: Some(SpaceId::new(2)),
            ..thread_guest_same
        };
        assert_eq!(may_post(&actor, &thread_guest_cross), Ok(()));

        // ChannelGuest allowed on ongoing channel.
        let channel_guest = PostRoom {
            space: Some(SpaceId::new(2)),
            lifetime: ScopeLifetime::Ongoing,
            membership: Some(ScopeRole::ChannelGuest),
            ..base_room()
        };
        assert_eq!(may_post(&actor, &channel_guest), Ok(()));

        // ExternalPrincipal allowed as member in its own non-personal Space.
        let ext_actor = PostActor {
            agent_id: agent("external-bot"),
            space: SpaceId::new(2),
            principal_kind: AgentPrincipalKind::ExternalPrincipal,
            ..base_actor()
        };
        let ext_room = PostRoom {
            space: Some(SpaceId::new(2)),
            ..base_room()
        };
        assert_eq!(may_post(&ext_actor, &ext_room), Ok(()));
    }

    #[test]
    fn may_post_denies_non_member_cross_space_and_wrong_guest_lifetime() {
        let actor = base_actor();

        // Member in another Space is refused here.
        let cross_space = PostRoom {
            space: Some(SpaceId::new(2)),
            ..base_room()
        };
        assert_eq!(
            may_post(&actor, &cross_space),
            Err(PostRefusal::CrossSpaceForbidden {
                actor_space: SpaceId::PERSONAL,
                room_space: SpaceId::new(2),
            })
        );
        assert_eq!(
            may_post(&actor, &cross_space).unwrap_err().code(),
            "cross_space_forbidden"
        );

        // Non-member in same Space and other Space.
        for space in [SpaceId::PERSONAL, SpaceId::new(2)] {
            let non_member = PostRoom {
                space: Some(space),
                membership: None,
                ..base_room()
            };
            assert_eq!(
                may_post(&actor, &non_member),
                Err(PostRefusal::NotRoomMember {
                    agent: actor.agent_id.clone(),
                    room_id: non_member.room_id,
                })
            );
        }

        // ExternalPrincipal non-member and Personal Space member.
        let ext_actor = PostActor {
            agent_id: agent("external-bot"),
            space: SpaceId::new(2),
            principal_kind: AgentPrincipalKind::ExternalPrincipal,
            ..base_actor()
        };
        assert_eq!(
            may_post(
                &ext_actor,
                &PostRoom {
                    space: Some(SpaceId::new(2)),
                    membership: None,
                    ..base_room()
                }
            ),
            Err(PostRefusal::ExternalPrincipalForbidden)
        );
        assert_eq!(
            may_post(
                &ext_actor,
                &PostRoom {
                    space: Some(SpaceId::PERSONAL),
                    membership: Some(ScopeRole::Member),
                    ..base_room()
                }
            ),
            Err(PostRefusal::ExternalPrincipalForbidden)
        );

        // ThreadGuest only on Bounded; ChannelGuest only on Ongoing.
        for lifetime in [ScopeLifetime::Ongoing, ScopeLifetime::Direct] {
            assert_eq!(
                may_post(
                    &actor,
                    &PostRoom {
                        lifetime,
                        membership: Some(ScopeRole::ThreadGuest),
                        ..base_room()
                    }
                ),
                Err(PostRefusal::GuestBoundedOnly)
            );
        }
        for lifetime in [ScopeLifetime::Bounded, ScopeLifetime::Direct] {
            assert_eq!(
                may_post(
                    &actor,
                    &PostRoom {
                        lifetime,
                        membership: Some(ScopeRole::ChannelGuest),
                        ..base_room()
                    }
                ),
                Err(PostRefusal::GuestChannelOnly)
            );
        }
    }

    #[test]
    fn may_post_enforces_guest_session_and_disabled_agents() {
        // Guest session allowed only on its exact origin room.
        let guest_actor = PostActor {
            is_guest_session: true,
            origin_room_id: Some(RoomId::new(20)),
            ..base_actor()
        };
        assert_eq!(
            may_post(
                &guest_actor,
                &PostRoom {
                    room_id: RoomId::new(20),
                    lifetime: ScopeLifetime::Bounded,
                    membership: Some(ScopeRole::ThreadGuest),
                    ..base_room()
                }
            ),
            Ok(())
        );
        // Guest session posting elsewhere is always refused, even with membership.
        assert_eq!(
            may_post(
                &guest_actor,
                &PostRoom {
                    room_id: RoomId::new(21),
                    membership: Some(ScopeRole::Member),
                    ..base_room()
                }
            ),
            Err(PostRefusal::GuestCrossRoomForbidden)
        );
        // Guest session with unknown origin fails closed.
        let guest_no_origin = PostActor {
            origin_room_id: None,
            ..guest_actor
        };
        assert_eq!(
            may_post(&guest_no_origin, &base_room()),
            Err(PostRefusal::GuestCrossRoomForbidden)
        );

        // Disabled and legacy-orphaned agents always denied (member or guest).
        let disabled = PostActor {
            enabled: false,
            ..base_actor()
        };
        assert_eq!(
            may_post(&disabled, &base_room()).unwrap_err().code(),
            "agent_disabled"
        );
        assert_eq!(
            may_post(
                &disabled,
                &PostRoom {
                    lifetime: ScopeLifetime::Bounded,
                    membership: Some(ScopeRole::ThreadGuest),
                    ..base_room()
                }
            )
            .unwrap_err()
            .code(),
            "agent_disabled"
        );
        let orphaned = PostActor {
            agent_id: AgentId::LEGACY_ORPHANED,
            ..base_actor()
        };
        assert_eq!(
            may_post(&orphaned, &base_room()).unwrap_err().code(),
            "agent_disabled"
        );
    }

    #[test]
    fn may_post_enforces_missing_space_bridges_owner_and_family() {
        // Rooms without a valid Space fail closed even for member, guest, and main.
        let main_actor = PostActor {
            agent_id: AgentId::MAIN,
            ..base_actor()
        };
        for bad_space in [None, Some(SpaceId::new(0))] {
            let room = PostRoom {
                space: bad_space,
                ..base_room()
            };
            assert_eq!(
                may_post(&base_actor(), &room),
                Err(PostRefusal::MissingRoomSpace {
                    room_id: room.room_id
                })
            );
            assert_eq!(
                may_post(
                    &base_actor(),
                    &PostRoom {
                        lifetime: ScopeLifetime::Bounded,
                        membership: Some(ScopeRole::ThreadGuest),
                        ..room.clone()
                    }
                ),
                Err(PostRefusal::MissingRoomSpace {
                    room_id: room.room_id
                })
            );
            assert_eq!(
                may_post(&main_actor, &room),
                Err(PostRefusal::MissingRoomSpace {
                    room_id: room.room_id
                })
            );
        }

        // External bridge and owner voice refused even for main.
        assert_eq!(
            may_post(
                &main_actor,
                &PostRoom {
                    is_external_bridge: true,
                    ..base_room()
                }
            ),
            Err(PostRefusal::ExternalBridgeRefused)
        );
        assert_eq!(
            may_post(
                &main_actor,
                &PostRoom {
                    send_as_owner: true,
                    ..base_room()
                }
            ),
            Err(PostRefusal::OwnerVoiceRefused)
        );

        // Family room refused for specialist, allowed for main when same-Space member.
        let family_room = PostRoom {
            is_family_room: true,
            ..base_room()
        };
        assert_eq!(
            may_post(&base_actor(), &family_room),
            Err(PostRefusal::FamilyRoomForbidden)
        );
        assert_eq!(may_post(&main_actor, &family_room), Ok(()));
    }

    #[test]
    fn looks_like_external_bridge_target_matches_bridge_prefixes_and_jids() {
        let whatsapp_user = ["15550001111", "s.whatsapp.net"].join("@");
        let whatsapp_group = ["120363000000", "g.us"].join("@");
        let linked_device = ["9999", "lid"].join("@");
        for raw in [
            "slack:C01234",
            "  SLACK:C01234 ",
            "whatsapp:+15550001111",
            "wa:12345",
            "email:team@example.com",
            "mailto:team@example.com",
            "sms:+15550001111",
            "imessage:user@example.com",
            "telegram:12345",
            "discord:98765",
            whatsapp_user.as_str(),
            whatsapp_group.as_str(),
            linked_device.as_str(),
        ] {
            assert!(looks_like_external_bridge_target(raw), "{raw}");
        }
        for raw in ["", "Main", "#general", "general", "42", "thread-42", "ops"] {
            assert!(!looks_like_external_bridge_target(raw), "{raw}");
        }
    }
}
